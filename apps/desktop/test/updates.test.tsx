// @vitest-environment jsdom
import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../src/App';
import { createSidecarBridge, type SidecarToApp } from '../src/bridge';
import { createBrowserSettingsStore, DEFAULT_LOCAL_SETTINGS } from '../src/state';
import { createTauriUpdates, type UpdateStatus, type Updates } from '../src/updates';
import { CLOUD_SESSION, createFakeAuth } from './fake-auth';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  localStorage.clear();
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

const render = (el: ReactElement) => act(async () => root.render(el));
const button = (text: string) => [...container.querySelectorAll('button')].find((b) => b.textContent?.trim() === text) ?? null;
const click = (text: string) => act(async () => button(text)!.click());

function setup(initial: UpdateStatus, { signedIn = true, firstRunDone = true } = {}) {
  let emit: (s: UpdateStatus) => void = () => undefined;
  const updates = {
    status: vi.fn(async () => initial),
    check: vi.fn(async () => undefined),
    install: vi.fn(async () => undefined),
    subscribe: vi.fn(async (handler: (s: UpdateStatus) => void) => {
      emit = handler;
      return () => undefined;
    }),
  } satisfies Updates;
  let toApp: (ev: SidecarToApp) => void = () => undefined;
  const bridge = createSidecarBridge({
    send: async () => undefined,
    listen: async (h) => {
      toApp = h;
      return () => undefined;
    },
  });
  const settingsStore = createBrowserSettingsStore();
  settingsStore.save({ ...DEFAULT_LOCAL_SETTINGS, computerName: 'Studio Mac', firstRunDone });
  const sendNotification = vi.fn(async () => undefined);
  const openExternal = vi.fn(async () => undefined);
  const el = (
    <App
      bridge={bridge}
      auth={createFakeAuth(signedIn ? CLOUD_SESSION : null)}
      settingsStore={settingsStore}
      updates={updates}
      sendNotification={sendNotification}
      openExternal={openExternal}
    />
  );
  return {
    el,
    updates,
    sendNotification,
    openExternal,
    emit: (s: UpdateStatus) => act(async () => emit(s)),
    engine: (ev: SidecarToApp) => act(async () => toApp(ev)),
  };
}

const agent = { keyName: 'tiktok-bot', profileId: 'p1', profileName: 'Agent' };

describe('updates', () => {
  it('offers a restart once an update is ready, and tells people who only see the tray', async () => {
    const t = setup({ current: '0.1.6', state: 'idle' });
    await render(t.el);
    expect(container.textContent).not.toContain('is ready');
    await t.emit({ current: '0.1.6', state: 'downloading', version: '0.1.7' });
    expect(container.textContent).not.toContain('is ready');
    await t.emit({ current: '0.1.6', state: 'ready', version: '0.1.7' });
    await t.emit({ current: '0.1.6', state: 'ready', version: '0.1.7' });
    expect(container.textContent).toContain('Unstuck 0.1.7 is ready');
    expect(t.sendNotification).toHaveBeenCalledTimes(1);
    expect(t.sendNotification).toHaveBeenCalledWith('Unstuck 0.1.7 is ready', expect.stringContaining('quit'));
    await click('Restart to update');
    expect(t.updates.install).toHaveBeenCalledTimes(1);
    await t.emit({ current: '0.1.6', state: 'installing', version: '0.1.7' });
    expect(container.textContent).toContain('Updating to Unstuck 0.1.7');
    expect(button('Restart to update')).toBeNull();
  });

  it('waits while an agent is connected', async () => {
    const t = setup({ current: '0.1.6', state: 'ready', version: '0.1.7' });
    await render(t.el);
    await t.engine({ t: 'status', state: 'agent', agent });
    expect(button('Restart to update')!.disabled).toBe(true);
    expect(container.textContent).toContain('when your agent is done');
    await t.engine({ t: 'status', state: 'ready' });
    expect(button('Restart to update')!.disabled).toBe(false);
  });

  it('Later hides this version only', async () => {
    const t = setup({ current: '0.1.6', state: 'ready', version: '0.1.7' });
    await render(t.el);
    await click('Later');
    expect(container.textContent).not.toContain('0.1.7 is ready');
    await t.emit({ current: '0.1.6', state: 'ready', version: '0.1.8' });
    expect(container.textContent).toContain('0.1.8 is ready');
  });

  it('shows why a restart was refused', async () => {
    const t = setup({ current: '0.1.6', state: 'ready', version: '0.1.7' });
    t.updates.install.mockRejectedValueOnce('An agent is connected.');
    await render(t.el);
    await click('Restart to update');
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('An agent is connected.');
  });

  it('explains a failed install and links the download', async () => {
    const t = setup({ current: '0.1.6', state: 'install_failed', detail: 'Read-only file system' });
    await render(t.el);
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('Read-only file system');
    await click('Download it');
    expect(t.openExternal).toHaveBeenCalledWith('https://github.com/velmlabs/unstuck/releases');
  });

  it.each([{ signedIn: false }, { firstRunDone: false }])('also shows before the hub (%o)', async (options) => {
    const t = setup({ current: '0.1.6', state: 'ready', version: '0.1.7' }, options);
    await render(t.el);
    expect(button('Restart to update')).not.toBeNull();
  });

  it('Settings shows the version and checks on request', async () => {
    const t = setup({ current: '0.1.6', state: 'idle' });
    await render(t.el);
    await click('Settings');
    expect(container.textContent).toContain('Unstuck 0.1.6');
    await click('Check for updates');
    expect(t.updates.check).toHaveBeenCalledTimes(1);
    for (const [status, text] of [
      [{ state: 'checking' }, 'Checking'],
      [{ state: 'latest' }, 'latest version'],
      [{ state: 'downloading', version: '0.1.7' }, 'Downloading 0.1.7'],
      [{ state: 'ready', version: '0.1.7' }, '0.1.7 installs when you restart or quit'],
      [{ state: 'check_failed', detail: 'no network' }, "Couldn't check: no network"],
      [{ state: 'install_failed', detail: 'read-only' }, "Couldn't install: read-only"],
    ] as const) {
      await t.emit({ current: '0.1.6', ...status } as UpdateStatus);
      expect(container.textContent).toContain(text);
    }
    await t.emit({ current: '0.1.6', state: 'checking' });
    expect(button('Check for updates')!.disabled).toBe(true);
    await t.emit({ current: '0.1.6', state: 'off' });
    expect(button('Check for updates')).toBeNull();
    expect(container.textContent).toContain('built without automatic updates');
  });

  it('talks to Rust', async () => {
    const invoke = vi.fn(async () => ({ current: '0.1.6', state: 'latest' }));
    const listen = vi.fn(async (_: string, h: (e: { payload: unknown }) => void) => {
      h({ payload: { current: '0.1.6', state: 'checking' } });
      return () => undefined;
    });
    const updates = createTauriUpdates({ invoke, listen } as unknown as Parameters<typeof createTauriUpdates>[0]);
    expect(await updates.status()).toEqual({ current: '0.1.6', state: 'latest' });
    await updates.check();
    await updates.install();
    expect(invoke.mock.calls.map((c: unknown[]) => c[0])).toEqual(['update_status', 'update_check', 'update_install']);
    const seen = vi.fn();
    await updates.subscribe(seen);
    expect(listen).toHaveBeenCalledWith('update', expect.any(Function));
    expect(seen).toHaveBeenCalledWith({ current: '0.1.6', state: 'checking' });
  });
});
