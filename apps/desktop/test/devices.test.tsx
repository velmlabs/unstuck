import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSidecarBridge, type AppToSidecar, type SidecarToApp, type SidecarTransport } from '../src/bridge';
import {
  createCloudApi,
  type CloudApi,
  type CloudDeviceInfo,
  type CloudPairingCode,
} from '../src/cloud-api';
import { createFakeAuth } from './fake-auth';
import { createBrowserSettingsStore, visibleTabsForMode } from '../src/state';
import { App } from '../src/App';
import { Devices } from '../src/screens/Devices';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root | null = null;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
});

afterEach(() => {
  if (root) {
    act(() => {
      root?.unmount();
    });
    root = null;
  }
  container.remove();
  vi.restoreAllMocks();
});

async function render(el: ReactElement): Promise<void> {
  root = createRoot(container);
  await act(async () => {
    root!.render(el);
  });
}

async function click(el: Element | null): Promise<void> {
  expect(el).not.toBeNull();
  await act(async () => {
    (el as HTMLElement).click();
  });
}

async function setInputValue(input: HTMLInputElement, value: string): Promise<void> {
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
    setter?.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

function findButton(label: string | RegExp, scope: ParentNode = container): HTMLButtonElement | null {
  const buttons = Array.from(scope.querySelectorAll('button'));
  return (
    buttons.find((b) => {
      const text = b.textContent?.trim() ?? '';
      return typeof label === 'string' ? text === label : label.test(text);
    }) ?? null
  );
}

function createFakeTransport(): SidecarTransport {
  return {
    async send(_cmd: AppToSidecar) {},
    async listen(_h: (ev: SidecarToApp) => void) {
      return () => {};
    },
  };
}

const SAMPLE_DEVICES: CloudDeviceInfo[] = [
  {
    id: 'dev_phone_1',
    label: 'iPhone 15',
    createdAt: 1700000000000,
    lastSeenAt: 1700001000000,
    push: true,
    telegram: true,
    pushSubscribed: true,
    telegramLinked: true,
    telegramAnyBrowser: false,
    kind: 'phone',
  },
  {
    id: 'dev_android_1',
    label: 'Pixel 9',
    createdAt: 1700000100000,
    lastSeenAt: 1700001100000,
    push: false,
    telegram: false,
    pushSubscribed: false,
    telegramLinked: false,
    app: true,
    appRegistered: true,
    kind: 'android',
  },
  {
    id: 'dev_browser_1',
    label: 'Chrome on Linux',
    createdAt: 1700000200000,
    lastSeenAt: 1700001200000,
    push: false,
    telegram: false,
    pushSubscribed: false,
    telegramLinked: false,
    kind: 'browser',
  },
  {
    id: 'dev_desk_1',
    label: 'Work Mac',
    createdAt: 1700000300000,
    lastSeenAt: 1700001300000,
    push: false,
    telegram: false,
    pushSubscribed: false,
    telegramLinked: false,
    kind: 'desktop',
    platform: 'darwin',
    online: true,
    connectedAgent: 'Claude Code',
  },
  {
    id: 'dev_desk_2',
    label: 'Home PC',
    createdAt: 1700000400000,
    lastSeenAt: 1699000000000,
    push: false,
    telegram: false,
    pushSubscribed: false,
    telegramLinked: false,
    kind: 'desktop',
    platform: 'win32',
    online: false,
    connectedAgent: null,
  },
];

const SAMPLE_PAIRING_CODE: CloudPairingCode = {
  code: 'ABCD2345',
  display: 'ABCD-2345',
  url: 'https://view.unstuck.sh/pair#c=ABCD2345',
  expiresAt: 1700000600000,
};

function createMockCloudApi(overrides: Partial<CloudApi> = {}): CloudApi {
  return {
    getHistoryStats: vi.fn(async () => ({
      days: 30,
      started: true,
      totals: { takeovers: 0, opened: 0, notOpened: 0, running: 0 },
      medianOpenedMs: null,
      daily: [],
      byKey: [],
    })),
    getHistory: vi.fn(async () => ({ takeovers: [], next: null, retentionDays: 30 })),
    listKeys: vi.fn(async () => []),
    createKey: vi.fn(async () => ({ id: 'k1', key: 'usk_1' })),
    updateKey: vi.fn(async () => undefined),
    revokeKey: vi.fn(async () => undefined),
    getBilling: vi.fn(async () => ({
      month: '2026-12',
      freeUsed: 0,
      freeLimit: 20,
      credits: 0,
      purchases: [],
      recent: [],
      plan: null,
      subscriptionStatus: null,
      emailsUsed: 0,
      emailQuota: 0,
    })),
    startCheckout: vi.fn(async () => 'https://polar.sh/checkout/p500'),
    startPlanCheckout: vi.fn(async () => 'https://polar.sh/checkout/pro'),
    getPortalUrl: vi.fn(async () => null),
    renameSelf: vi.fn(async (name) => ({ id: 'dev_desk_1', name })),
    listDevices: vi.fn(async () => SAMPLE_DEVICES),
    renameDevice: vi.fn(async () => undefined),
    deleteDevice: vi.fn(async () => undefined),
    testDevice: vi.fn(async () => [{ channel: 'push', status: 'sent' }]),
    createPairingCode: vi.fn(async () => SAMPLE_PAIRING_CODE),
    ...overrides,
  };
}

describe('CloudApi devices and pairing methods', () => {
  it('calls Cloud device and pairing endpoints through the Rust transport with exact JSON shapes', async () => {
    const calls: Array<{ url: string; method: string; body: string | null }> = [];
    const fetchFn = vi.fn(async (url: string, init: RequestInit) => {
      const method = init.method ?? 'GET';
      calls.push({ url, method, body: init.body ? String(init.body) : null });

      if (url.endsWith('/api/v1/devices') && method === 'GET') {
        return new Response(JSON.stringify({ devices: SAMPLE_DEVICES, phonePage: 'https://view.unstuck.sh/pair' }), {
          status: 200,
        });
      }
      if (url.endsWith('/api/v1/devices/dev_phone_1') && method === 'PATCH') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/api/v1/devices/dev_phone_1/test') && method === 'POST') {
        return new Response(JSON.stringify({ results: [{ channel: 'push', status: 'sent' }] }), { status: 200 });
      }
      if (url.endsWith('/api/v1/devices/dev_phone_1') && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/api/v1/devices/pairing-codes') && method === 'POST') {
        return new Response(JSON.stringify(SAMPLE_PAIRING_CODE), { status: 201 });
      }
      return new Response('not found', { status: 404 });
    });

    const api = createCloudApi({
      transport: async (method, path, body) => {
        const res = await fetchFn(`https://unstuck.sh${path}`, { method, body: body === undefined ? undefined : JSON.stringify(body) });
        return { status: res.status, body: await res.json().catch(() => null) };
      },
    });

    const devices = await api.listDevices();
    expect(devices).toHaveLength(5);
    expect(devices[0]?.label).toBe('iPhone 15');

    await api.renameDevice('dev_phone_1', 'Work iPhone');
    const results = await api.testDevice('dev_phone_1');
    expect(results).toEqual([{ channel: 'push', status: 'sent' }]);
    await api.deleteDevice('dev_phone_1');
    const code = await api.createPairingCode();
    expect(code.display).toBe('ABCD-2345');
    expect(code.url).toBe('https://view.unstuck.sh/pair#c=ABCD2345');

    expect(calls.map((c) => `${c.method} ${new URL(c.url).pathname}`)).toEqual([
      'GET /api/v1/devices',
      'PATCH /api/v1/devices/dev_phone_1',
      'POST /api/v1/devices/dev_phone_1/test',
      'DELETE /api/v1/devices/dev_phone_1',
      'POST /api/v1/devices/pairing-codes',
    ]);
    expect(calls[1]?.body).toBe(JSON.stringify({ label: 'Work iPhone' }));
  });
});

describe('Devices screen', () => {
  it('lists paired phones, Android apps, browsers, and desktops with status and connected agent', async () => {
    const cloudApi = createMockCloudApi();
    await render(<Devices cloudApi={cloudApi} onCopy={vi.fn()} currentDesktopId="dev_desk_1" />);

    const text = container.textContent ?? '';
    expect(text).toContain('iPhone 15');
    expect(text).toContain('Phone');
    expect(text).toContain('Push, Telegram');

    expect(text).toContain('Pixel 9');
    expect(text).toContain('Android app');
    expect(text).toContain('App notifications ready');

    expect(text).toContain('Chrome on Linux');
    expect(text).toContain('Browser');

    expect(text).toContain('Work Mac');
    expect(text).toContain('(this computer)');
    expect(text).toContain('Desktop · macOS');
    expect(text).toContain('Online');
    expect(text).toContain('Claude Code');

    expect(text).toContain('Home PC');
    expect(text).toContain('Desktop · Windows');
    expect(text).toContain('Offline');

    // Desktop rows must NOT show "Test alert"; phone/android/browser rows do
    const rows = Array.from(container.querySelectorAll('tbody tr'));
    expect(rows).toHaveLength(5);
    expect(findButton('Test alert', rows[0]!)).not.toBeNull();
    expect(findButton('Test alert', rows[1]!)).not.toBeNull();
    expect(findButton('Test alert', rows[2]!)).not.toBeNull();
    expect(findButton('Test alert', rows[3]!)).toBeNull();
    expect(findButton('Test alert', rows[4]!)).toBeNull();
  });

  it('supports rename, test alert, and remove with confirmation', async () => {
    const cloudApi = createMockCloudApi({
      testDevice: vi
        .fn()
        .mockResolvedValueOnce([{ channel: 'push', status: 'sent' }])
        .mockResolvedValueOnce([]),
    });
    await render(<Devices cloudApi={cloudApi} onCopy={vi.fn()} />);

    const rows = Array.from(container.querySelectorAll('tbody tr'));

    // Rename iPhone 15 -> cancel first, then save
    await click(findButton('Rename', rows[0]!));
    const input1 = container.querySelector<HTMLInputElement>('input[aria-label="Edit device name"]');
    expect(input1?.value).toBe('iPhone 15');
    await click(findButton('Cancel', rows[0]!));
    expect(container.querySelector('input[aria-label="Edit device name"]')).toBeNull();

    await click(findButton('Rename', rows[0]!));
    const input2 = container.querySelector<HTMLInputElement>('input[aria-label="Edit device name"]')!;
    await setInputValue(input2, 'Personal iPhone');
    await click(findButton('Save', rows[0]!));
    expect(cloudApi.renameDevice).toHaveBeenCalledWith('dev_phone_1', 'Personal iPhone');

    // Test alert on iPhone 15 (sent) and Chrome on Linux (no channels)
    await click(findButton('Test alert', rows[0]!));
    expect(cloudApi.testDevice).toHaveBeenCalledWith('dev_phone_1');
    expect(container.textContent).toContain('push (sent)');

    await click(findButton('Test alert', rows[2]!));
    expect(cloudApi.testDevice).toHaveBeenCalledWith('dev_browser_1');
    expect(container.textContent).toContain('No active alert channels');

    // Remove Pixel 9 with confirmation: Cancel first, then Confirm remove
    await click(findButton('Remove', rows[1]!));
    expect(cloudApi.deleteDevice).not.toHaveBeenCalled();
    const dialog1 = container.querySelector('[role="dialog"]');
    expect(dialog1?.textContent).toContain('Pixel 9');
    await click(findButton('Cancel', dialog1!));
    expect(container.querySelector('[role="dialog"]')).toBeNull();
    expect(cloudApi.deleteDevice).not.toHaveBeenCalled();

    await click(findButton('Remove', rows[1]!));
    const dialog2 = container.querySelector('[role="dialog"]')!;
    await click(findButton('Confirm remove', dialog2));
    expect(cloudApi.deleteDevice).toHaveBeenCalledWith('dev_android_1');
  });

  it('opens the Pair a phone modal, renders pairing code, URL, expiry, and copies them', async () => {
    const cloudApi = createMockCloudApi();
    const onCopy = vi.fn();
    await render(<Devices cloudApi={cloudApi} onCopy={onCopy} />);

    await click(findButton('Pair a phone'));
    expect(cloudApi.createPairingCode).toHaveBeenCalledTimes(1);

    const dialog = container.querySelector('[role="dialog"]');
    expect(dialog).not.toBeNull();
    expect(dialog?.textContent).toContain('ABCD-2345');
    expect(dialog?.textContent).toContain('https://view.unstuck.sh/pair#c=ABCD2345');
    expect(dialog?.textContent).toContain('Expires');

    await click(findButton('Copy code', dialog!));
    expect(onCopy).toHaveBeenCalledWith('ABCD-2345');

    await click(findButton('Copy link', dialog!));
    expect(onCopy).toHaveBeenCalledWith('https://view.unstuck.sh/pair#c=ABCD2345');

    await click(findButton('Done', dialog!));
    expect(container.querySelector('[role="dialog"]')).toBeNull();
    // Refreshes list after closing pairing modal
    expect(cloudApi.listDevices).toHaveBeenCalledTimes(2);
  });

  it('renders empty state and surfaces API errors cleanly', async () => {
    const emptyApi = createMockCloudApi({
      listDevices: vi.fn(async () => []),
      createPairingCode: vi.fn(async () => {
        throw new Error('too_many_codes');
      }),
    });
    await render(<Devices cloudApi={emptyApi} onCopy={vi.fn()} />);

    expect(container.textContent).toContain('No devices paired yet');
    await click(findButton('Pair a phone'));
    expect(container.textContent).toContain('too_many_codes');

    const failApi = createMockCloudApi({
      listDevices: vi.fn(async () => {
        throw new Error('network_down');
      }),
    });
    act(() => {
      root?.unmount();
    });
    await render(<Devices cloudApi={failApi} onCopy={vi.fn()} />);
    expect(container.textContent).toContain('network_down');

    // Error paths on rename, test, and remove, plus desktop removal warning and fallback labels
    const actionErrApi = createMockCloudApi({
      listDevices: vi.fn(async () => [
        {
          id: 'dev_and_2',
          label: 'Tablet',
          createdAt: 1700000000000,
          lastSeenAt: 1700000000000,
          push: false,
          telegram: false,
          pushSubscribed: false,
          telegramLinked: false,
          app: true,
          appRegistered: false,
          kind: 'android' as const,
        },
        {
          id: 'dev_desk_plain',
          label: 'Linux Box',
          createdAt: 1700000000000,
          lastSeenAt: 1700000000000,
          push: false,
          telegram: false,
          pushSubscribed: false,
          telegramLinked: false,
          kind: 'desktop' as const,
          online: false,
        },
      ]),
      renameDevice: vi.fn(async () => {
        throw new Error('rename_failed');
      }),
      testDevice: vi.fn(async () => {
        throw new Error('test_failed');
      }),
      deleteDevice: vi.fn(async () => {
        throw new Error('delete_failed');
      }),
    });
    act(() => {
      root?.unmount();
    });
    await render(<Devices cloudApi={actionErrApi} onCopy={vi.fn()} />);
    expect(container.textContent).toContain('Waiting for app');
    expect(container.textContent).toContain('Desktop');

    const rows = Array.from(container.querySelectorAll('tbody tr'));
    await click(findButton('Rename', rows[0]!));
    const input = container.querySelector<HTMLInputElement>('input[aria-label="Edit device name"]')!;
    await setInputValue(input, 'New Tablet');
    await click(findButton('Save', rows[0]!));
    expect(container.textContent).toContain('rename_failed');

    await click(findButton('Test alert', rows[0]!));
    expect(container.textContent).toContain('test_failed');

    await click(findButton('Remove', rows[1]!));
    const dialog = container.querySelector('[role="dialog"]')!;
    expect(dialog.textContent).toContain('disconnected and signed out');
    await click(findButton('Confirm remove', dialog));
    expect(container.textContent).toContain('delete_failed');
  });
});

describe('Devices tab mode gating in App', () => {
  it('shows Devices tab in Cloud mode and opens the Devices screen', async () => {
    const bridge = createSidecarBridge(createFakeTransport());
    const secrets = createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'dev_desk_1' });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Work Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });
    const cloudApi = createMockCloudApi();

    await render(
      <App
        bridge={bridge}
        auth={secrets}
        settingsStore={settingsStore}
        cloudApiFactory={() => cloudApi}
        fetchInbox={vi.fn(async () => ({ status: 200, items: [], rejectedCount: 0 }))}
      />,
    );

    const devicesTab = findButton('Devices');
    expect(devicesTab).not.toBeNull();
    await click(devicesTab);
    expect(cloudApi.listDevices).toHaveBeenCalled();
    expect(container.textContent).toContain('iPhone 15');
    expect(container.textContent).toContain('Work Mac');
  });

  it('has a Devices tab in self-hosted mode, without the account part', async () => {
    expect(visibleTabsForMode('self-hosted').map((t) => t.id)).toContain('devices');
    expect(visibleTabsForMode('cloud').map((t) => t.id)).toContain('devices');

    const bridge = createSidecarBridge(createFakeTransport());
    const secrets = createFakeAuth({ mode: 'self-hosted', relayUrl: 'wss://relay.self.example' });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Self Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    await render(<App bridge={bridge} auth={secrets} settingsStore={settingsStore} />);

    await click(findButton('Devices'));
    expect(container.querySelector('h1')?.textContent).toBe('Devices');
    expect(container.textContent).not.toContain('Pair a phone');
  });
});

describe('computer name', () => {
  const fresh = (computerName: string) => {
    const store = createBrowserSettingsStore();
    store.save({ computerName, startAtLogin: false, askEveryConnect: true, allowPrivate: false, allowedKeys: [], firstRunDone: true });
    return store;
  };

  it('replaces the default "My Computer" with the OS name and renames this desktop in Cloud', async () => {
    const settingsStore = fresh('My Computer');
    const cloudApi = createMockCloudApi();
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'dev_desk_1' })}
        settingsStore={settingsStore}
        cloudApiFactory={() => cloudApi}
        getComputerName={async () => "Kresna's MacBook Pro"}
        fetchInbox={vi.fn(async () => ({ status: 200, items: [], rejectedCount: 0 }))}
      />,
    );
    await act(async () => {});
    expect(settingsStore.load().computerName).toBe("Kresna's MacBook Pro");
    expect(cloudApi.renameSelf).toHaveBeenCalledWith("Kresna's MacBook Pro");
  });

  it('keeps a name the user chose', async () => {
    const settingsStore = fresh('Work Mac');
    const cloudApi = createMockCloudApi();
    const getComputerName = vi.fn(async () => 'Something Else');
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'dev_desk_1' })}
        settingsStore={settingsStore}
        cloudApiFactory={() => cloudApi}
        getComputerName={getComputerName}
        fetchInbox={vi.fn(async () => ({ status: 200, items: [], rejectedCount: 0 }))}
      />,
    );
    await act(async () => {});
    expect(settingsStore.load().computerName).toBe('Work Mac');
    expect(getComputerName).not.toHaveBeenCalled();
    expect(cloudApi.renameSelf).not.toHaveBeenCalled();
  });

  it('before sign-in, only the local name changes (sign-in sends it to Cloud)', async () => {
    const settingsStore = fresh('My Computer');
    const cloudApi = createMockCloudApi();
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth(null)}
        settingsStore={settingsStore}
        cloudApiFactory={() => cloudApi}
        getComputerName={async () => 'Studio Mac'}
      />,
    );
    await act(async () => {});
    expect(settingsStore.load().computerName).toBe('Studio Mac');
    expect(cloudApi.renameSelf).not.toHaveBeenCalled();
  });
});
