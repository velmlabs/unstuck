import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSidecarBridge, type AppToSidecar, type SidecarToApp, type SidecarTransport } from '../src/bridge';
import { AuthRevokedError, type CloudApi, type CloudBilling, type CloudHistoryPage, type CloudKeyInfo, type CloudTakeoverStats } from '../src/cloud-api';
import { computePkceChallenge } from '../src/auth';
import { createFakeAuth } from './fake-auth';
import {
  allowedKeyPairs,
  buildConnectSnippet,
  createBrowserSettingsStore,
  errorMessage,
  migrateAllowedKeys,
  statusLabel,
  visibleTabsForMode,
} from '../src/state';
import { App } from '../src/App';
import { Approve } from '../src/screens/Approve';
import { NeedsYou, needsYouAsk } from '../src/screens/NeedsYou';
import { SetupGuide, type SetupGuideProps } from '../src/screens/SetupGuide';
import { Overview } from '../src/screens/Overview';
import { Browsers } from '../src/screens/Browsers';
import { History } from '../src/screens/History';
import { Keys } from '../src/screens/Keys';
import { Billing } from '../src/screens/Billing';
import { Settings } from '../src/screens/Settings';

// React 19 act environment flag for jsdom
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

async function setInputValue(input: HTMLInputElement | HTMLSelectElement, value: string): Promise<void> {
  await act(async () => {
    const proto = input instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
    setter?.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

function findButton(label: string | RegExp): HTMLButtonElement | null {
  const buttons = Array.from(container.querySelectorAll('button'));
  return (
    buttons.find((b) => {
      const text = b.textContent?.trim() ?? '';
      return typeof label === 'string' ? text === label : label.test(text);
    }) ?? null
  );
}

function createFakeTransport() {
  const sent: AppToSidecar[] = [];
  let handler: ((ev: SidecarToApp) => void) | null = null;
  const transport: SidecarTransport = {
    async send(cmd) {
      sent.push(cmd);
    },
    async listen(h) {
      handler = h;
      return () => {
        handler = null;
      };
    },
  };
  return {
    transport,
    sent,
    emit(ev: SidecarToApp) {
      act(() => {
        handler?.(ev);
      });
    },
  };
}

function createMockCloudApi(overrides: Partial<CloudApi> = {}): CloudApi {
  const stats: CloudTakeoverStats = {
    days: 30,
    started: true,
    totals: { takeovers: 14, opened: 11, notOpened: 3, running: 0 },
    medianOpenedMs: 3500,
    daily: [{ date: '2026-12-01', opened: 4, notOpened: 1 }],
    byKey: [{ keyId: 'k1', keyName: 'Claude', takeovers: 14, opened: 11 }],
  };
  const historyPage: CloudHistoryPage = {
    takeovers: [
      {
        sessionId: 'sess_cloud_1',
        openedAt: 1700000000000,
        keyId: 'k1',
        keyName: 'Claude',
        state: 'opened',
        durationMs: 4000,
        charge: 'free',
        alerts: [{ channel: 'push', status: 'sent' }],
      },
    ],
    next: 'cursor_next',
    retentionDays: 30,
  };
  const keys: CloudKeyInfo[] = [
    {
      id: 'k1',
      name: 'Claude',
      prefix: 'usk_1111',
      createdAt: 1700000000000,
      lastUsedAt: 1700001000000,
      revokedAt: null,
      canAlert: true,
    },
  ];
  const billing: CloudBilling = {
    month: '2026-12',
    freeUsed: 4,
    freeLimit: 20,
    credits: 500,
    purchases: [],
    recent: [],
    plan: 'pro',
    subscriptionStatus: 'active',
    emailsUsed: 12,
    emailQuota: 500,
    relayUsage: { bytes: 1_500_000_000, capBytes: 50 * 1024 * 1024 * 1024 },
  };
  return {
    getHistoryStats: vi.fn(async () => stats),
    getHistory: vi.fn(async (q) =>
      q?.before
        ? {
            takeovers: [
              {
                sessionId: 'sess_cloud_2',
                openedAt: 1699999000000,
                keyId: 'k1',
                keyName: 'Claude',
                state: 'not_opened' as const,
                durationMs: null,
                charge: 'credit' as const,
                alerts: [],
              },
            ],
            next: null,
            retentionDays: 30,
          }
        : historyPage,
    ),
    listKeys: vi.fn(async () => keys),
    createKey: vi.fn(async () => ({ id: 'k2', key: 'usk_created_secret' })),
    updateKey: vi.fn(async () => undefined),
    revokeKey: vi.fn(async () => undefined),
    getBilling: vi.fn(async () => billing),
    startCheckout: vi.fn(async () => 'https://polar.sh/checkout/p500'),
    startPlanCheckout: vi.fn(async () => 'https://polar.sh/checkout/pro'),
    getPortalUrl: vi.fn(async () => 'https://polar.sh/portal/abc'),
    renameSelf: vi.fn(async (name) => ({ id: 'desk_1', name })),
    listDevices: vi.fn(async () => []),
    renameDevice: vi.fn(async () => undefined),
    deleteDevice: vi.fn(async () => undefined),
    testDevice: vi.fn(async () => []),
    createPairingCode: vi.fn(async () => ({
      code: 'ABCD2345',
      display: 'ABCD-2345',
      url: 'https://view.unstuck.sh/pair#c=ABCD2345',
      expiresAt: 1700000600000,
    })),
    ...overrides,
  };
}

describe('Phase 1 individual screens', () => {
  it('Approve buttons send once, always, and deny decisions', async () => {
    const onDecision = vi.fn();
    await render(
      <Approve
        approval={{ sessionId: 's42', keyId: 'key_42', keyName: 'Claude', keyHint: 'ab12', profileId: 'work', profileName: 'Work' }}
        onDecision={onDecision}
      />,
    );

    expect(container.textContent).toContain('Claude');
    expect(container.textContent).toContain('…ab12');
    expect(container.textContent).toContain('Work');

    await click(findButton('Allow once'));
    await click(findButton('Always allow'));
    await click(findButton('Deny'));
    expect(onDecision).toHaveBeenNthCalledWith(1, 's42', 'once');
    expect(onDecision).toHaveBeenNthCalledWith(2, 's42', 'always');
    expect(onDecision).toHaveBeenNthCalledWith(3, 's42', 'deny');
  });

  it('NeedsYou banner sends done / cant_solve and triggers notification', async () => {
    const onAnswer = vi.fn();
    const onNotify = vi.fn();
    await render(
      <NeedsYou prompt={{ site: 'bank.example', kind: '2fa' }} onAnswer={onAnswer} onNotify={onNotify} />,
    );

    expect(container.textContent).toContain('Your agent needs you: Enter a code on bank.example');
    expect(onNotify).toHaveBeenCalledWith('Your agent needs you', 'Enter a code on bank.example');
    for (const [kind, words] of [['challenge', "Verify you're human"], ['login', 'Log in'], ['approval', 'Approve a sign-in']] as const) {
      expect(needsYouAsk(kind)).toBe(words);
    }

    await click(findButton('Done'));
    await click(findButton("Can't solve"));
    expect(onAnswer).toHaveBeenNthCalledWith(1, 'done');
    expect(onAnswer).toHaveBeenNthCalledWith(2, 'cant_solve');
  });

  describe('SetupGuide', () => {
    function guide(overrides: Partial<SetupGuideProps> = {}) {
      const props: SetupGuideProps = {
        computerName: 'Work Mac',
        mode: 'cloud',
        agent: null,
        error: null,
        onOpenAgentBrowser: vi.fn(async () => undefined),
        onCopy: vi.fn(),
        onOpenKeys: vi.fn(),
        onDone: vi.fn(),
        ...overrides,
      };
      return { props, el: <SetupGuide {...props} /> };
    }
    const heading = () => container.querySelector('h1')?.textContent;
    const current = () => container.querySelector('[aria-current="step"]')?.textContent;

    it('walks through how it works, the browser, connecting and staying in control', async () => {
      const { props, el } = guide();
      await render(el);
      expect(heading()).toBe('Your agent uses Chrome on this computer');
      expect(current()).toContain('How it works');
      expect(container.querySelector('svg[role="img"] title')?.textContent).toContain('Unstuck Cloud');
      expect(findButton('Back')).toBeNull();

      await click(findButton('Next'));
      expect(heading()).toBe('Log in to the sites your agent needs');
      // Screen readers and the keyboard follow the step.
      expect(document.activeElement).toBe(container.querySelector('h1'));
      await click(findButton('Open the Agent browser'));
      expect(props.onOpenAgentBrowser).toHaveBeenCalledTimes(1);
      expect(container.textContent).toContain('Chrome is opening');

      await click(findButton('Next'));
      expect(heading()).toBe('Connect your agent');
      expect(container.textContent).toContain('unstuck.remoteBrowser({ desktop: "Work Mac" })');
      expect(container.textContent).toContain('Waiting for your agent');
      await click(findButton('Copy'));
      expect(props.onCopy).toHaveBeenLastCalledWith(expect.stringContaining('remoteBrowser({ desktop: "Work Mac" })'));
      expect(findButton('Copied')).not.toBeNull();
      await click(findButton('Command line'));
      expect(findButton('Copied')).toBeNull();
      await click(findButton('Copy'));
      expect(props.onCopy).toHaveBeenLastCalledWith(expect.stringContaining('desktop connect --desktop "Work Mac"'));
      await click(findButton('Open API Keys'));
      expect(props.onOpenKeys).toHaveBeenCalledTimes(1);

      await click(findButton('Next'));
      expect(heading()).toBe('You stay in control');
      expect(findButton('Skip')).toBeNull();
      await click(findButton('Back'));
      expect(heading()).toBe('Connect your agent');
      await click(findButton('Next'));
      await click(findButton('Finish'));
      expect(props.onDone).toHaveBeenCalledTimes(1);
    });

    it('can be skipped, and shows an own relay instead of the Cloud', async () => {
      const { props, el } = guide({ mode: 'self-hosted' });
      await render(el);
      expect(container.querySelector('svg[role="img"] title')?.textContent).toContain('your relay');
      expect(container.textContent).not.toContain('Unstuck Cloud');
      await click(findButton('Next'));
      await click(findButton('Next'));
      expect(findButton('Open API Keys')).toBeNull();
      await click(findButton('Skip'));
      expect(props.onDone).toHaveBeenCalledTimes(1);
    });

    it('says when the agent connects', async () => {
      const { el } = guide({ agent: { keyName: 'tiktok-bot', profileId: 'p1', profileName: 'Agent' } });
      await render(el);
      await click(findButton('Next'));
      await click(findButton('Next'));
      expect(container.querySelector('[role="status"]')?.textContent).toContain('An agent that calls itself “tiktok-bot” is connected');
    });

    it.each([
      [{ error: 'chrome_missing' } as const, "Google Chrome isn't installed"],
      [{ error: 'chrome_missing', detail: 'spawn EACCES' } as const, "Chrome didn't open: spawn EACCES"],
    ])('explains why Chrome did not open (%o)', async (error, text) => {
      const { el } = guide({ error });
      await render(el);
      await click(findButton('Next'));
      await click(findButton('Open the Agent browser'));
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(text);
      expect(container.textContent).not.toContain('Chrome is opening');
    });

    it('shows a failed request to open Chrome, and clears it on the next try', async () => {
      const onOpenAgentBrowser = vi.fn().mockRejectedValueOnce('sidecar process is not running').mockResolvedValue(undefined);
      const { el } = guide({ onOpenAgentBrowser });
      await render(el);
      await click(findButton('Next'));
      await click(findButton('Open the Agent browser'));
      expect(container.querySelector('[role="alert"]')?.textContent).toContain('sidecar process is not running');
      await click(findButton('Open the Agent browser'));
      expect(container.querySelector('[role="alert"]')).toBeNull();
      expect(container.textContent).toContain('Chrome is opening');
    });
  });

  it('Overview shows Stop agent ONLY while an agent is connected and loads Cloud stats only in Cloud mode', async () => {
    const cloudApi = createMockCloudApi();
    const onStopAgent = vi.fn();

    await render(
      <Overview
        mode="cloud"
        status="ready"
        agent={null}
        computerName="Studio Mac"
        cloudApi={cloudApi}
        onStopAgent={onStopAgent}
        onCopy={vi.fn()}
      />,
    );

    expect(findButton('Stop agent')).toBeNull();
    expect(cloudApi.getHistoryStats).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('14');

    // Re-render with connected agent
    act(() => {
      root!.render(
        <Overview
          mode="cloud"
          status="agent"
          agent={{ keyName: 'Claude', profileId: 'p1', profileName: 'Default', site: 'github.com' }}
          computerName="Studio Mac"
          cloudApi={cloudApi}
          onStopAgent={onStopAgent}
          onCopy={vi.fn()}
        />,
      );
    });

    await click(findButton('Stop agent'));
    expect(onStopAgent).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('github.com');

    await click(findButton(/Copy snippet/i));
    expect(container.textContent).toContain('Copied');

    // Self-hosted hides Cloud stats
    const selfApi = createMockCloudApi();
    act(() => {
      root!.render(
        <Overview
          mode="self-hosted"
          status="ready"
          agent={null}
          computerName="Self Box"
          cloudApi={selfApi}
          onStopAgent={onStopAgent}
          onCopy={vi.fn()}
        />,
      );
    });
    expect(selfApi.getHistoryStats).not.toHaveBeenCalled();

    // Error loading stats falls back cleanly
    const failingApi = createMockCloudApi({
      getHistoryStats: vi.fn(async () => {
        throw new Error('network');
      }),
    });
    await act(async () => {
      root!.render(
        <Overview
          mode="cloud"
          status="offline"
          agent={null}
          computerName="Cloud Box"
          cloudApi={failingApi}
          onStopAgent={onStopAgent}
          onCopy={vi.fn()}
        />,
      );
    });
    expect(container.textContent).toContain('Offline');
  });

  it('Browsers creates, renames, opens, wipes, deletes profiles and stops active agent', async () => {
    const onSend = vi.fn();
    const onStopAgent = vi.fn();
    const onOpenBrowser = vi.fn();
    await render(
      <Browsers
        profiles={[
          { id: 'default', name: 'Default', isDefault: true, active: false },
          { id: 'work', name: 'Work', isDefault: false, active: true },
        ]}
        agent={{
          keyName: 'Claude',
          profileId: 'work',
          profileName: 'Work',
          site: 'linear.app',
          tabs: [{ id: 't1', title: 'Linear Inbox', url: 'https://linear.app' }],
        }}
        onSend={onSend}
        onOpenBrowser={onOpenBrowser}
        onStopAgent={onStopAgent}
      />,
    );

    expect(onSend).toHaveBeenCalledWith({ t: 'profile_list' });
    expect(container.textContent).toContain('Linear Inbox');

    const input = container.querySelector('input[placeholder*="New profile"]') as HTMLInputElement;
    await setInputValue(input, 'Personal');
    await click(findButton('Create profile'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_create', name: 'Personal' });

    await click(findButton('Open'));
    expect(onOpenBrowser).toHaveBeenCalledWith('default');

    await click(findButton('Rename'));
    const renameInput = container.querySelector('input[aria-label="Rename profile"]') as HTMLInputElement;
    await setInputValue(renameInput, 'Primary');
    await click(findButton('Save'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_rename', id: 'default', name: 'Primary' });

    await click(findButton('Wipe'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_wipe', id: 'default' });

    await click(findButton('Delete'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_delete', id: 'work' });

    await click(findButton('Stop agent'));
    expect(onStopAgent).toHaveBeenCalledTimes(1);
  });

  it('History renders Cloud + local rows, filters, paginates, and skips Cloud calls in self-hosted mode', async () => {
    const cloudApi = createMockCloudApi();
    await render(
      <History
        mode="cloud"
        cloudApi={cloudApi}
        localActivity={[{ at: 1700000500000, text: 'Agent connected to Default' }]}
      />,
    );

    expect(cloudApi.getHistory).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('sess_cloud_1');
    expect(container.textContent).toContain('Agent connected to Default');

    const keyFilter = container.querySelector('input[aria-label="Filter by key"]') as HTMLInputElement;
    await setInputValue(keyFilter, 'k1');
    const stateFilter = container.querySelector('select[aria-label="Filter by status"]') as HTMLSelectElement;
    await setInputValue(stateFilter, 'opened');
    expect(cloudApi.getHistory).toHaveBeenCalledWith(expect.objectContaining({ key: 'k1', state: 'opened' }));

    await click(findButton('Load more'));
    expect(cloudApi.getHistory).toHaveBeenCalledWith(expect.objectContaining({ before: 'cursor_next' }));

    const selfApi = createMockCloudApi();
    act(() => {
      root!.render(
        <History
          mode="self-hosted"
          cloudApi={selfApi}
          localActivity={[{ at: 1700000500000, text: 'Local check completed' }]}
        />,
      );
    });
    expect(selfApi.getHistory).not.toHaveBeenCalled();
    expect(container.textContent).toContain('Local check completed');
  });

  it('Keys lists, creates, renames, copies, toggles can_alert, and revokes via Bearer API', async () => {
    const cloudApi = createMockCloudApi();
    const onCopy = vi.fn();
    await render(<Keys cloudApi={cloudApi} onCopy={onCopy} />);

    expect(container.textContent).toContain('Claude');
    expect(container.textContent).toContain('usk_1111');

    const input = container.querySelector('input[placeholder*="Key name"]') as HTMLInputElement;
    await setInputValue(input, 'CI Runner');
    await click(findButton('Create key'));
    expect(cloudApi.createKey).toHaveBeenCalledWith('CI Runner');
    expect(container.textContent).toContain('usk_created_secret');

    await click(findButton('Copy key'));
    expect(onCopy).toHaveBeenCalledWith('usk_created_secret');

    await click(findButton('Rename'));
    const editInput = container.querySelector('input[aria-label="Edit key name"]') as HTMLInputElement;
    await setInputValue(editInput, 'Claude Desktop');
    await click(findButton('Save'));
    expect(cloudApi.updateKey).toHaveBeenCalledWith('k1', { name: 'Claude Desktop' });

    const checkbox = container.querySelector('input[type="checkbox"]') as HTMLInputElement;
    await click(checkbox);
    expect(cloudApi.updateKey).toHaveBeenCalledWith('k1', { canAlert: false });

    await click(findButton('Revoke'));
    expect(cloudApi.revokeKey).toHaveBeenCalledWith('k1');
  });

  it('Billing opens Polar URL via opener and refreshes on window focus', async () => {
    const cloudApi = createMockCloudApi();
    const openExternal = vi.fn(async () => undefined);
    await render(<Billing cloudApi={cloudApi} openExternal={openExternal} />);

    expect(cloudApi.getBilling).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('500');
    expect(container.textContent).toContain('50 GB');
    expect(container.textContent).toContain('pro');

    await click(findButton(/Buy 500 credits/i));
    expect(cloudApi.startCheckout).toHaveBeenCalledWith('p500');
    expect(openExternal).toHaveBeenCalledWith('https://polar.sh/checkout/p500');

    await click(findButton(/Buy 2,500 credits/i));
    expect(cloudApi.startCheckout).toHaveBeenCalledWith('p2500');

    await click(findButton('Basic plan'));
    await click(findButton('Pro plan'));
    await click(findButton('Scale plan'));
    expect(cloudApi.startPlanCheckout).toHaveBeenCalledWith('basic');
    expect(cloudApi.startPlanCheckout).toHaveBeenCalledWith('pro');
    expect(cloudApi.startPlanCheckout).toHaveBeenCalledWith('scale');

    await click(findButton(/Manage subscription/i));
    expect(cloudApi.getPortalUrl).toHaveBeenCalledTimes(1);
    expect(openExternal).toHaveBeenCalledWith('https://polar.sh/portal/abc');

    // Window focus refreshes billing
    await act(async () => {
      window.dispatchEvent(new Event('focus'));
    });
    expect(cloudApi.getBilling).toHaveBeenCalledTimes(2);

    // Error state & free tier (no plan / no relayUsage)
    const errApi = createMockCloudApi({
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
      startCheckout: vi.fn(async () => {
        throw new Error('polar_unavailable');
      }),
    });
    await act(async () => {
      root!.render(<Billing cloudApi={errApi} openExternal={openExternal} />);
    });
    expect(container.textContent).toContain('None');
    await click(findButton(/Buy 500 credits/i));
    expect(container.textContent).toContain('polar_unavailable');
  });

  it('Keys displays API errors cleanly', async () => {
    const errApi = createMockCloudApi({
      listKeys: vi.fn(async () => {
        throw new Error('keys_down');
      }),
      createKey: vi.fn(async () => {
        throw new Error('key_limit');
      }),
    });
    await render(<Keys cloudApi={errApi} onCopy={vi.fn()} />);
    expect(container.textContent).toContain('keys_down');
    const input = container.querySelector('input[placeholder*="Key name"]') as HTMLInputElement;
    await setInputValue(input, 'Extra');
    await click(findButton('Create key'));
    expect(container.textContent).toContain('key_limit');
  });

  it('Settings updates local toggles, renames computer via Cloud API, removes allowed keys, and signs out', async () => {
    const onUpdateSettings = vi.fn();
    const onRenameComputer = vi.fn(async () => undefined);
    const onToggleAutostart = vi.fn(async () => undefined);
    const onSignOut = vi.fn(async () => undefined);

    await render(
      <Settings
        mode="cloud"
        relayUrl="wss://relay.unstuck.sh"
        settings={{
          computerName: 'Old Mac',
          startAtLogin: false,
          askEveryConnect: true,
          allowPrivate: false,
          allowedKeys: [{ keyId: 'key_1', keyHint: '1234', keyName: 'Claude', profileId: 'work', profileName: 'Work' }],
          firstRunDone: true,
        }}
        onUpdateSettings={onUpdateSettings}
        onRenameComputer={onRenameComputer}
        onToggleAutostart={onToggleAutostart}
        onSignOut={onSignOut}
      />,
    );

    const nameInput = container.querySelector('input[aria-label="Computer name"]') as HTMLInputElement;
    await setInputValue(nameInput, 'New Mac');
    await click(findButton('Save name'));
    expect(onRenameComputer).toHaveBeenCalledWith('New Mac');

    const checkboxes = Array.from(container.querySelectorAll('input[type="checkbox"]')) as HTMLInputElement[];
    await click(checkboxes[0]!);
    expect(onToggleAutostart).toHaveBeenCalledWith(true);
    await click(checkboxes[1]!);
    expect(onUpdateSettings).toHaveBeenCalledWith(expect.objectContaining({ askEveryConnect: false }));
    await click(checkboxes[2]!);
    expect(onUpdateSettings).toHaveBeenCalledWith(expect.objectContaining({ allowPrivate: true }));

    expect(container.textContent).toContain('An agent that calls itself “Claude” (…1234) on Work');
    await click(findButton('Remove'));
    expect(onUpdateSettings).toHaveBeenCalledWith(expect.objectContaining({ allowedKeys: [] }));

    await click(findButton('Sign out'));
    expect(onSignOut).toHaveBeenCalledTimes(1);

    // Self-hosted mode with no allowed keys
    act(() => {
      root!.render(
        <Settings
          mode="self-hosted"
          relayUrl="wss://relay.self.test"
          settings={{
            computerName: 'Self Box',
            startAtLogin: true,
            askEveryConnect: false,
            allowPrivate: true,
            allowedKeys: [],
            firstRunDone: true,
          }}
          onUpdateSettings={onUpdateSettings}
          onRenameComputer={onRenameComputer}
          onToggleAutostart={onToggleAutostart}
          onSignOut={onSignOut}
        />,
      );
    });
    expect(container.textContent).toContain('No keys are always allowed');
    expect(container.textContent).toContain('Self-hosted');
  });
});

describe('State helpers', () => {
  it('supports Phase 2 slots, status labels, snippets, errorMessage, and storage resilience', () => {
    const withPhase2 = visibleTabsForMode('cloud', { includePhase2: true }).map((t) => t.id);
    expect(withPhase2).toContain('inbox');
    expect(withPhase2).toContain('devices');
    expect(statusLabel('ready')).toBe('Ready');
    expect(statusLabel('agent')).toBe('Agent connected');
    expect(statusLabel('needs_you')).toBe('Needs you');
    expect(statusLabel('offline')).toBe('Offline');
    // The name is quoted, not stripped: Cloud matches the desktop by its exact name.
    expect(buildConnectSnippet("Kresna's Mac").js).toContain(`desktop: "Kresna's Mac"`);
    expect(buildConnectSnippet('a $b `c`').cli).toBe('npx -y @velmlabs/unstuck-engine desktop connect --desktop "a \\$b \\`c\\`"');
    // The real CLI: `unstuck desktop connect` from the published engine package (there is no unstuck-cli package).
    expect(buildConnectSnippet("Kresna's Mac").cli).toBe(`npx -y @velmlabs/unstuck-engine desktop connect --desktop "Kresna's Mac"`);
    expect(errorMessage(new Error('boom'), 'fallback')).toBe('boom');
    expect(errorMessage('non-error', 'fallback')).toBe('fallback');

    const badStorage = {
      getItem: () => '{invalid-json',
      setItem: () => {
        throw new Error('quota');
      },
    } as unknown as Storage;
    const store = createBrowserSettingsStore(badStorage);
    expect(store.load().computerName).toBe('My Computer');
    expect(store.loadActivity()).toEqual([]);
    store.save(store.load());
    store.saveActivity([{ at: 1, text: 'hi' }]);
  });

  it('drops old hint-only always-allowed entries so the user re-approves', () => {
    const entry = { keyId: 'key_1', keyHint: 'ab12', keyName: 'Claude', profileId: 'work', profileName: 'Work' };
    const map = new Map<string, string>();
    const storage = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => void map.set(k, v),
    } as unknown as Storage;
    map.set(
      'unstuck.desktop.settings.v1',
      JSON.stringify({ computerName: 'Mac', askEveryConnect: false, allowedKeys: ['ab12', 'cd34', { ...entry, extra: 1 }, { keyId: 'k' }] }),
    );
    const loaded = createBrowserSettingsStore(storage).load();
    expect(loaded.allowedKeys).toEqual([entry]);
    expect(loaded.askEveryConnect).toBe(false);
    expect(migrateAllowedKeys(['ab12'])).toEqual([]);
    expect(migrateAllowedKeys(undefined)).toEqual([]);
    expect(migrateAllowedKeys([null, { ...entry, profileId: '' }])).toEqual([]);
    expect(allowedKeyPairs([entry])).toEqual([{ keyId: 'key_1', profileId: 'work' }]);
  });
});

describe('Hub shell integration (App)', () => {
  it('pairs via OwnRelay, hides Cloud-only tabs (API Keys, Billing), and shows Activity tab', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth();
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Dev Box',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    await render(
      <App
        bridge={bridge}
        auth={secrets}
        settingsStore={settingsStore}
        openExternal={vi.fn(async () => undefined)}
      />,
    );

    await click(findButton(/Use my own relay/i));
    const urlInput = container.querySelector('input[aria-label="Relay URL"]') as HTMLInputElement;
    const codeInput = container.querySelector('input[aria-label="Pairing code"]') as HTMLInputElement;
    await setInputValue(urlInput, 'wss://relay.self.test');
    await setInputValue(codeInput, 'SELF-9999');
    await click(findButton('Connect relay'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });

    expect(secrets.pairSelfHosted).toHaveBeenCalledWith({ relayUrl: 'wss://relay.self.test', code: 'SELF-9999', name: 'Dev Box' });

    // Self-hosted sidebar hides API Keys and Billing, shows Activity
    expect(container.textContent).toContain('Overview');
    expect(container.textContent).toContain('Browsers & Sessions');
    expect(container.textContent).toContain('Activity');
    expect(container.textContent).toContain('Settings');
    expect(container.textContent).not.toContain('API Keys');
    expect(container.textContent).not.toContain('Billing');
  });

  it('returns to SignIn on sidecar auth_revoked event and on Cloud 401 AuthRevokedError', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh' });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Cloud Mac',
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
        openExternal={vi.fn(async () => undefined)}
      />,
    );

    expect(container.textContent).toContain('API Keys');
    expect(container.textContent).toContain('Billing');

    // Sidecar emits auth_revoked -> returns to SignIn
    fake.emit({ t: 'error', error: 'auth_revoked', detail: 'desktop removed' });
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.textContent).toContain('Sign in with Unstuck');
    expect(container.textContent).toContain('signed out');
    expect(secrets.signOut).toHaveBeenCalledWith(false);

    // Now test 401 AuthRevokedError from Cloud API
    const secrets2 = createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh' });
    const revokingApi = createMockCloudApi({
      getHistoryStats: vi.fn(async () => {
        throw new AuthRevokedError();
      }),
    });

    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport().transport)}
        auth={secrets2}
        settingsStore={settingsStore}
        cloudApiFactory={(onUnauthorized) => ({
          ...revokingApi,
          getHistoryStats: async () => {
            onUnauthorized();
            throw new AuthRevokedError();
          },
        })}
        openExternal={vi.fn(async () => undefined)}
      />,
    );

    expect(container.textContent).toContain('Sign in with Unstuck');
  });

  it('completes Cloud PKCE deep-link sign-in, the setup guide, all Hub tabs, overlays, and Settings sign-out', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth();
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Kresna Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: false,
    });

    let openedUrl = '';
    const openExternal = vi.fn(async (url: string) => {
      openedUrl = url;
    });
    let deepLinkHandler: ((url: string) => void) | null = null;
    const setAutostart = vi.fn(async () => undefined);
    const sendNotification = vi.fn(async () => undefined);
    const onStatusChange = vi.fn();

    const cloudApi = createMockCloudApi();

    await render(
      <App
        bridge={bridge}
        auth={secrets}
        settingsStore={settingsStore}
        openExternal={openExternal}
        setAutostart={setAutostart}
        sendNotification={sendNotification}
        onStatusChange={onStatusChange}
        cloudApiFactory={() => cloudApi}
        subscribeDeepLink={(h) => {
          deepLinkHandler = h;
          return () => {
            deepLinkHandler = null;
          };
        }}
      />,
    );

    // Toggle short code form and cancel back
    await click(findButton('Enter a code instead'));
    expect(container.textContent).toContain('Short sign-in code');
    await click(findButton('Cancel'));

    // Start Cloud PKCE sign-in
    await click(findButton('Sign in with Unstuck'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(openedUrl).toContain('https://unstuck.sh/desktop/login?');
    const state = new URL(openedUrl).searchParams.get('state')!;

    // Deliver deep-link callback
    await act(async () => {
      deepLinkHandler?.(`unstuck://auth/callback?code=cb_123&state=${encodeURIComponent(state)}`);
      await new Promise((r) => setTimeout(r, 30));
    });

    expect(secrets.cloudSignIn).toHaveBeenCalledWith(expect.objectContaining({ code: 'cb_123', name: 'Kresna Mac' }));

    // Should land on the setup guide
    expect(container.textContent).toContain('Your agent uses Chrome on this computer');
    await click(findButton('Next'));
    fake.emit({ t: 'error', error: 'chrome_missing' });
    expect(container.textContent).toContain("Google Chrome isn't installed");
    await click(findButton('Open the Agent browser'));
    expect(fake.sent).toContainEqual({ t: 'open_agent_browser' });
    expect(container.textContent).not.toContain("Google Chrome isn't installed");
    await click(findButton('Skip'));
    expect(settingsStore.load().firstRunDone).toBe(true);

    // It can be opened again from Overview, and leads to the API keys.
    await click(findButton('Setup guide'));
    await click(findButton('Next'));
    await click(findButton('Next'));
    await click(findButton('Open API Keys'));
    expect(container.querySelector('.topbar-title')?.textContent).toContain('API Keys');
    await click(findButton(/^Overview/));

    // Emit sidecar activity, always_allowed, approve_request, and needs_you
    fake.emit({ t: 'activity', at: 1700000100000, text: 'Connected to example.com' });
    fake.emit({ t: 'always_allowed', keyId: 'key_auto', keyHint: 'auto', keyName: 'Auto Bot', profileId: 'default', profileName: 'Default' });
    fake.emit({
      t: 'approve_request',
      sessionId: 's_modal',
      keyId: 'key_c',
      keyName: 'Claude',
      keyHint: 'ab12',
      profileId: 'default',
      profileName: 'Default',
    });
    fake.emit({ t: 'needs_you', site: 'bank.example', kind: '2fa' });
    // The main window only points at the prompt windows; it cannot approve or answer.
    expect(container.textContent).not.toContain('Approve agent connection');
    expect(container.textContent).toContain('An agent that calls itself “Claude” wants to use Default');
    expect(container.textContent).toContain('Your agent needs you: Enter a code on bank.example');
    expect(findButton('Allow once')).toBeNull();
    expect(findButton('Done')).toBeNull();
    await click(findButton('Review'));
    await click(findButton('Show'));

    // Visit every Cloud tab
    await click(findButton('Browsers & Sessions'));
    expect(container.textContent).toContain('Isolated Chrome profiles');

    await click(findButton('History'));
    expect(container.textContent).toContain('Cloud takeover history');
    expect(container.textContent).toContain('Connected to example.com');

    await click(findButton('API Keys'));
    expect(container.textContent).toContain('usk_1111');

    await click(findButton('Billing'));
    expect(container.textContent).toContain('Email-alert subscription');

    await click(findButton('Settings'));
    expect(container.textContent).toContain('An agent that calls itself “Auto Bot” (…auto) on Default');
    const nameInput = container.querySelector('input[aria-label="Computer name"]') as HTMLInputElement;
    await setInputValue(nameInput, 'Renamed Mac');
    await click(findButton('Save name'));
    expect(cloudApi.renameSelf).toHaveBeenCalledWith('Renamed Mac');

    const autostartBox = container.querySelectorAll('input[type="checkbox"]')[0] as HTMLInputElement;
    await click(autostartBox);
    expect(setAutostart).toHaveBeenCalledWith(true);

    // Settings changes go to the engine as key/profile pairs (no names).
    const askBox = container.querySelectorAll('input[type="checkbox"]')[1] as HTMLInputElement;
    await click(askBox);
    expect(fake.sent).toContainEqual({
      t: 'settings',
      allowPrivate: false,
      askEveryConnect: false,
      allowedKeys: [{ keyId: 'key_auto', profileId: 'default' }],
    });

    await click(findButton('Sign out'));
    expect(secrets.signOut).toHaveBeenCalledWith(true);
    expect(fake.sent.some((c) => (c as { t: string }).t === 'quit')).toBe(false);
    expect(container.textContent).toContain('Sign in with Unstuck');
  });

  it('explains a keychain it may not read instead of looking signed out, and points at the prompt while it waits', async () => {
    vi.useFakeTimers();
    try {
      const auth = createFakeAuth({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh' });
      let deny: (e: unknown) => void = () => undefined;
      auth.status.mockReturnValue(new Promise((_, reject) => (deny = reject)));
      await render(<App bridge={createSidecarBridge(createFakeTransport().transport)} auth={auth} />);
      expect(container.textContent).not.toContain('Always Allow');
      await act(async () => void vi.advanceTimersByTime(1500));
      expect(container.textContent).toContain('Always Allow');

      await act(async () => deny('User canceled the operation.'));
      expect(container.textContent).toContain("couldn't read your saved sign-in");
      expect(container.textContent).toContain('Sign in with Unstuck');
      expect(container.textContent).not.toContain('Sign in once more');
    } finally {
      vi.useRealTimers();
    }
  });

  it('on a Mac, asks for one more sign-in after the update and never mentions keychain access', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15');
    vi.useFakeTimers();
    try {
      const auth = createFakeAuth(null);
      let fail: (e: unknown) => void = () => undefined;
      auth.status.mockReturnValue(new Promise((_, reject) => (fail = reject)));
      await render(<App bridge={createSidecarBridge(createFakeTransport().transport)} auth={auth} />);
      await act(async () => void vi.advanceTimersByTime(1500));
      expect(container.textContent).not.toContain('Always Allow');

      await act(async () => fail('Permission denied'));
      expect(container.textContent).toContain("couldn't read your saved sign-in on this Mac");
      expect(container.textContent).not.toContain('Always Allow');
      expect(container.textContent).toContain('Sign in once more');
    } finally {
      vi.useRealTimers();
      vi.restoreAllMocks();
    }
  });

  it.each([true, false])('says why the engine is not running, until it is (firstRunDone: %s)', async (firstRunDone) => {
    const fake = createFakeTransport();
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Win Box',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone,
    });
    await render(
      <App
        bridge={createSidecarBridge(fake.transport)}
        auth={createFakeAuth({ mode: 'self-hosted', relayUrl: 'wss://relay.self.test' })}
        settingsStore={settingsStore}
      />,
    );

    // Losing the relay is not an engine failure.
    fake.emit({ t: 'error', error: 'desktop_offline', detail: 'reconnecting' });
    expect(container.querySelector('[role="alert"]')).toBeNull();

    fake.emit({ t: 'error', error: 'engine_failed', detail: 'failed to spawn sidecar: No such file or directory' });
    const alert = container.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain("The browser engine isn't running");
    expect(alert?.textContent).toContain('No such file or directory');

    fake.emit({ t: 'error', error: 'engine_failed' });
    expect(container.querySelector('[role="alert"] code')).toBeNull();

    fake.emit({ t: 'profiles', profiles: [] });
    expect(container.querySelector('[role="alert"]')).toBeNull();
  });

  it('opens and closes auxiliary windows on approve_request/needs_you transitions and syncs initial prompt without touching tray or auth', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth({ mode: 'self-hosted', relayUrl: 'wss://relay.self.test' });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Win Box',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    const windows = {
      openApprove: vi.fn(async () => undefined),
      openNeedsYou: vi.fn(async () => undefined),
      closeAuxiliary: vi.fn(async () => undefined),
      getInitialPrompt: vi.fn(async (label: 'approve' | 'needs-you') =>
        label === 'approve'
          ? { sessionId: 's_init', keyId: 'key_cur', keyName: 'Cursor', keyHint: 'cd34', profileId: 'fin', profileName: 'Finance' }
          : { site: 'chase.com', kind: '2fa' as const },
      ),
    };

    await render(<App bridge={bridge} auth={secrets} settingsStore={settingsStore} windows={windows} />);

    // Trigger approve_request -> opens approve auxiliary window
    fake.emit({
      t: 'approve_request',
      sessionId: 's_aux',
      keyId: 'key_c',
      keyName: 'Claude',
      keyHint: 'ab12',
      profileId: 'work',
      profileName: 'Work',
    });
    // Rust stores the prompt from the engine; the main window only shows the window.
    expect(windows.openApprove).toHaveBeenCalledWith();
    await click(findButton('Review'));
    expect(windows.openApprove).toHaveBeenCalledTimes(2);

    // Answered in the approval window -> the banner goes and that window closes
    expect(container.textContent).toContain('wants to use');
    fake.emit({ t: 'approval_closed', sessionId: 's_aux' });
    expect(container.textContent).not.toContain('wants to use');
    expect(windows.closeAuxiliary).toHaveBeenCalledWith('approve');

    // Trigger needs_you -> opens needs-you auxiliary window
    fake.emit({ t: 'needs_you', site: 'bank.example', kind: '2fa' });
    expect(windows.openNeedsYou).toHaveBeenCalledWith();
    await click(findButton('Show'));
    expect(windows.openNeedsYou).toHaveBeenCalledTimes(2);

    // Prompt cleared -> closes needs-you auxiliary window
    fake.emit({ t: 'status', state: 'ready' });
    expect(windows.closeAuxiliary).toHaveBeenCalledWith('needs-you');

    // Auxiliary approve window renders initial prompt from Rust state and does NOT call onStatusChange / auth.status / subscribeDeepLink
    const auxFake = createFakeTransport();
    const auxBridge = createSidecarBridge(auxFake.transport);
    const spySecrets = createFakeAuth();
    const onStatusChange = vi.fn();
    const subscribeDeepLink = vi.fn(() => () => undefined);

    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={auxBridge}
        auth={spySecrets}
        windowKind="approve"
        windows={windows}
        onStatusChange={onStatusChange}
        subscribeDeepLink={subscribeDeepLink}
      />,
    );
    expect(onStatusChange).not.toHaveBeenCalled();
    expect(spySecrets.status).not.toHaveBeenCalled();
    expect(subscribeDeepLink).not.toHaveBeenCalled();
    expect(container.textContent).toContain('Cursor');
    expect(container.textContent).toContain('Finance');

    await click(findButton('Allow once'));
    expect(auxFake.sent).toContainEqual({ t: 'approve', sessionId: 's_init', decision: 'once' });
    expect(windows.closeAuxiliary).toHaveBeenCalledWith('approve');

    // Auxiliary needs-you window renders initial prompt from Rust state
    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={auxBridge}
        auth={spySecrets}
        windowKind="needs-you"
        windows={windows}
        onStatusChange={onStatusChange}
        subscribeDeepLink={subscribeDeepLink}
      />,
    );
    expect(onStatusChange).not.toHaveBeenCalled();
    expect(container.textContent).toContain('Your agent needs you: Enter a code on chase.com');

    await click(findButton('Done'));
    expect(auxFake.sent).toContainEqual({ t: 'needs_you_answer', outcome: 'done' });
    expect(windows.closeAuxiliary).toHaveBeenCalledWith('needs-you');
  });

  it('supports short-code sign-in, OwnRelay back button, and standalone approve/needs-you windows', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth();
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'ShortCode Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    const openExternal = vi.fn(async () => undefined);
    await render(
      <App
        bridge={bridge}
        auth={secrets}
        settingsStore={settingsStore}
        openExternal={openExternal}
        cloudApiFactory={() => createMockCloudApi()}
      />,
    );

    // Go to OwnRelay and come back
    await click(findButton('Use my own relay'));
    await click(findButton('Back'));
    expect(container.textContent).toContain('Sign in with Unstuck');

    // A code without a pending browser sign-in starts one instead of guessing a verifier
    await click(findButton('Enter a code instead'));
    let codeInput = container.querySelector('input[aria-label="Short sign-in code"]') as HTMLInputElement;
    await setInputValue(codeInput, 'ABCD-EFGH');
    await click(findButton('Verify code'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });
    expect(secrets.cloudSignIn).not.toHaveBeenCalled();
    expect(openExternal).toHaveBeenCalledTimes(1);
    const state = new URL((openExternal.mock.calls[0] as unknown as [string])[0]).searchParams.get('challenge');
    expect(container.textContent).toContain('Finish signing in in your browser');

    // Now the code is exchanged with that sign-in's verifier
    codeInput = container.querySelector('input[aria-label="Short sign-in code"]') as HTMLInputElement;
    await setInputValue(codeInput, 'ABCD-EFGH');
    await click(findButton('Verify code'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });
    const request = secrets.cloudSignIn.mock.calls[0]![0] as { verifier: string; shortCode: string };
    expect(request.shortCode).toBe('ABCD-EFGH');
    expect(await computePkceChallenge(request.verifier)).toBe(state);
    expect(container.textContent).toContain('Overview');

    // Standalone approve window
    act(() => {
      root?.unmount();
    });
    await render(<App bridge={bridge} auth={secrets} windowKind="approve" />);
    expect(container.textContent).toContain('No pending approval');
    fake.emit({
      t: 'approve_request',
      sessionId: 's_win',
      keyId: 'key_a',
      keyName: 'Agent',
      keyHint: '9999',
      profileId: 'work',
      profileName: 'Work',
    });
    await click(findButton('Deny'));
    expect(fake.sent).toContainEqual({ t: 'approve', sessionId: 's_win', decision: 'deny' });

    // Standalone needs-you window
    act(() => {
      root?.unmount();
    });
    await render(<App bridge={bridge} auth={secrets} windowKind="needs-you" />);
    expect(container.textContent).toContain('All clear');
    fake.emit({ t: 'needs_you', site: 'stripe.com', kind: 'challenge' });
    await click(findButton("Can't solve"));
    expect(fake.sent).toContainEqual({ t: 'needs_you_answer', outcome: 'cant_solve' });
  });

  it('pre-auth desktop shell exposes Sidebar, Browsers, Settings, and Connect account banner', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const secrets = createFakeAuth();

    await render(<App bridge={bridge} auth={secrets} />);
    expect(container.querySelector('aside.sidebar')).not.toBeNull();
    expect(container.textContent).toContain('Not connected');
    expect(container.textContent).toContain('Sign in with Unstuck');

    // Switch to Browsers & Sessions before signing in
    await click(findButton('Browsers & Sessions'));
    expect(container.textContent).toContain('Connect your account');
    expect(container.textContent).toContain('Isolated Chrome profiles');

    // Switch to Settings before signing in
    await click(findButton('Settings'));
    expect(container.textContent).toContain('Relay');

    // Jump back to Sign in via banner button
    await click(findButton('Sign in'));
    expect(container.textContent).toContain('Sign in with Unstuck');

    // Sidebar footer Connect account CTA also returns to Sign in
    await click(findButton('Settings'));
    await click(findButton('Connect account'));
    expect(container.textContent).toContain('Sign in with Unstuck');
  });

  it('Overview renders KPI quick links, local activity timeline, and JS/CLI snippet tabs', async () => {
    const cloudApi = createMockCloudApi();
    const onNavigate = vi.fn();

    await render(
      <Overview
        mode="cloud"
        status="ready"
        agent={null}
        computerName="Work Mac"
        cloudApi={cloudApi}
        profileCount={2}
        inboxWaitingCount={3}
        localActivity={[{ at: Date.now(), text: 'Agent connected to github.com' }]}
        onNavigate={onNavigate}
        onStopAgent={vi.fn()}
        onCopy={vi.fn()}
      />,
    );

    expect(container.textContent).toContain('Waiting for you');
    expect(container.textContent).toContain('Agent connected to github.com');

    await click(findButton('Manage'));
    expect(onNavigate).toHaveBeenCalledWith('browsers');
    await click(findButton('Open'));
    expect(onNavigate).toHaveBeenCalledWith('inbox');
    await click(findButton('History'));
    expect(onNavigate).toHaveBeenCalledWith('history');
    await click(findButton('View all'));
    expect(onNavigate).toHaveBeenLastCalledWith('history');

    // Switch snippet tabs
    await click(findButton('CLI'));
    expect(container.textContent).toContain('desktop connect --desktop');
    await click(findButton('TypeScript / JS'));
    expect(container.textContent).toContain('remoteBrowser');
  });
});
