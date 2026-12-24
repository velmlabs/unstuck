import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CLOUD_SESSION, createFakeAuth, SELF_HOSTED_SESSION } from './fake-auth';
import { createSidecarBridge, type SidecarTransport } from '../src/bridge';
import type { CloudApi } from '../src/cloud-api';
import { createBrowserSettingsStore } from '../src/state';
import { App } from '../src/App';
import { Sidebar } from '../src/components/Sidebar';
import {
  createInboxPoller,
  createTauriInboxFetch,
  DEFAULT_VIEW_ORIGIN,
  validateViewerUrl,
  type InboxItem,
  type InboxPollResult,
} from '../src/inbox';
import { Inbox } from '../src/screens/Inbox';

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
  vi.useRealTimers();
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

function findButton(label: string | RegExp): HTMLButtonElement | null {
  const buttons = Array.from(container.querySelectorAll('button'));
  return (
    buttons.find((b) => {
      const text = b.textContent?.trim() ?? '';
      return typeof label === 'string' ? text === label : label.test(text);
    }) ?? null
  );
}

function createFakeTransport(): SidecarTransport {
  return {
    async send() {},
    async listen() {
      return () => {};
    },
  };
}

function createStubCloudApi(): CloudApi {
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
    startCheckout: vi.fn(async () => 'https://polar.sh/checkout'),
    startPlanCheckout: vi.fn(async () => 'https://polar.sh/plan'),
    getPortalUrl: vi.fn(async () => null),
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
  };
}

describe('validateViewerUrl', () => {
  it('accepts https://view.unstuck.sh URLs and rejects untrusted origins/schemes', () => {
    expect(validateViewerUrl('https://view.unstuck.sh/s/sess_1#t=tok&k=key')).toBe(
      'https://view.unstuck.sh/s/sess_1#t=tok&k=key',
    );
    expect(validateViewerUrl('https://view.unstuck.sh/s/sess_2', DEFAULT_VIEW_ORIGIN)).toBe(
      'https://view.unstuck.sh/s/sess_2',
    );

    // Reject untrusted origins, non-https schemes, spoofed hosts, ports, userinfo, malformed URLs
    expect(validateViewerUrl('http://view.unstuck.sh/s/sess_1')).toBeNull();
    expect(validateViewerUrl('https://evil.example/s/sess_1')).toBeNull();
    expect(validateViewerUrl('https://view.unstuck.sh.evil.example/s/sess_1')).toBeNull();
    expect(validateViewerUrl('https://view.unstuck.sh:8443/s/sess_1')).toBeNull();
    expect(validateViewerUrl('https://user@view.unstuck.sh/s/sess_1')).toBeNull();
    expect(validateViewerUrl('javascript:alert(1)')).toBeNull();
    expect(validateViewerUrl('not a url')).toBeNull();
    expect(validateViewerUrl('http://view.unstuck.sh/s/sess_1', 'http://view.unstuck.sh')).toBeNull();
  });
});

function item(sessionId: string, extra: Partial<InboxItem> = {}): InboxItem {
  return {
    sessionId,
    kind: 'takeover',
    agentName: 'Agent',
    keyName: 'Agent',
    createdAt: 1700000000000,
    expiresAt: Date.now() + 600_000,
    site: 'example.com',
    reason: 'Need help',
    mode: 'control',
    viewerUrl: `https://view.unstuck.sh/s/${sessionId}`,
    ...extra,
  };
}

function ok(items: InboxItem[], rejectedCount = 0): InboxPollResult {
  return { status: 200, items, rejectedCount };
}

describe('createInboxPoller', () => {
  it('shows alerts unsealed by Rust, re-checks viewer URLs, and notifies each session once', async () => {
    const fetchInbox = vi.fn(async () =>
      ok(
        [
          item('sess_1', { agentName: 'Remote CI Agent', site: 'billing.stripe.com' }),
          item('sess_2', { mode: 'question', question: 'Should I merge PR #42 to main?' }),
          item('sess_evil', { viewerUrl: 'https://evil.example/s/sess_evil' }),
        ],
        1,
      ),
    );
    const onNewAlert = vi.fn();
    const poller = createInboxPoller({ fetchInbox, onNewAlert });

    const items = await poller.pollOnce();
    expect(items.map((i) => i.sessionId)).toEqual(['sess_1', 'sess_2']);
    expect(poller.getState().waitingCount).toBe(2);
    expect(poller.getState().rejectedCount).toBe(2);
    expect(items[1]).toMatchObject({ mode: 'question', question: 'Should I merge PR #42 to main?' });
    expect(onNewAlert).toHaveBeenCalledTimes(2);

    await poller.pollOnce();
    expect(onNewAlert).toHaveBeenCalledTimes(2);
  });

  it('handles 401, non-200 errors and failures from the Rust command', async () => {
    const onUnauthorized = vi.fn();
    const results: Array<() => Promise<InboxPollResult>> = [
      async () => ({ status: 401, error: 'unauthorized', items: [], rejectedCount: 0 }),
      async () => ({ status: 500, error: 'server_down', items: [], rejectedCount: 0 }),
      async () => ({ status: 502, items: [], rejectedCount: 0 }),
      async () => {
        throw new Error('offline');
      },
      async () => {
        throw 'network request failed';
      },
      async () => {
        throw undefined;
      },
    ];
    const poller = createInboxPoller({ fetchInbox: () => results.shift()!(), onUnauthorized });

    await poller.pollOnce();
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
    expect(poller.getState().error).toContain('unauthorized');
    await poller.pollOnce();
    expect(poller.getState().error).toBe('server_down');
    await poller.pollOnce();
    expect(poller.getState().error).toContain('502');
    await poller.pollOnce();
    expect(poller.getState().error).toBe('offline');
    await poller.pollOnce();
    expect(poller.getState().error).toBe('network request failed');
    await poller.pollOnce();
    expect(poller.getState().error).toBe('Failed to poll inbox');
  });

  it('polls on an interval via start()/stop()', async () => {
    vi.useFakeTimers();
    let call = 0;
    const fetchInbox = vi.fn(async () => {
      call += 1;
      return call === 1 ? ok([item('sess_min')]) : ok([]);
    });
    const poller = createInboxPoller({ fetchInbox, pollIntervalMs: 1000 });
    const states: number[] = [];
    const off = poller.subscribe((st) => states.push(st.waitingCount));

    poller.start();
    poller.start();
    await vi.waitFor(() => {
      expect(poller.getState().items).toHaveLength(1);
    });
    await vi.advanceTimersByTimeAsync(1000);
    await vi.waitFor(() => {
      expect(poller.getState().waitingCount).toBe(0);
    });
    poller.stop();
    off();
    const calls = fetchInbox.mock.calls.length;
    await vi.advanceTimersByTimeAsync(5000);
    expect(fetchInbox.mock.calls.length).toBe(calls);
    expect(states.length).toBeGreaterThan(0);
  });

  it('ignores polls that resolve out of order or after stop()', async () => {
    type Deferred<T> = { promise: Promise<T>; resolve: (v: T) => void; reject: (e: unknown) => void };
    function defer<T>(): Deferred<T> {
      let resolve!: (v: T) => void;
      let reject!: (e: unknown) => void;
      const promise = new Promise<T>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      return { promise, resolve, reject };
    }
    const queue = [defer<InboxPollResult>(), defer<InboxPollResult>(), defer<InboxPollResult>(), defer<InboxPollResult>()];
    const [req1, req2, req3, req4] = queue;
    const pending = [...queue];
    const fetchInbox = vi.fn(() => pending.shift()!.promise);
    const onNewAlert = vi.fn();
    const onUnauthorized = vi.fn();
    const poller = createInboxPoller({ fetchInbox, onNewAlert, onUnauthorized });

    const p1 = poller.pollOnce();
    const p2 = poller.pollOnce();
    req2!.resolve(ok([item('sess_new')]));
    await p2;
    req1!.resolve(ok([item('sess_old')]));
    await p1;
    expect(poller.getState().items.map((i) => i.sessionId)).toEqual(['sess_new']);
    expect(onNewAlert).toHaveBeenCalledTimes(1);

    const listener = vi.fn();
    poller.subscribe(listener);
    const p3 = poller.pollOnce();
    const p4 = poller.pollOnce();
    listener.mockClear();
    poller.stop();
    req3!.reject(new Error('late network error'));
    req4!.resolve({ status: 401, items: [], rejectedCount: 0 });
    await Promise.all([p3, p4]);
    expect(listener).not.toHaveBeenCalled();
    expect(onUnauthorized).not.toHaveBeenCalled();

    const before = fetchInbox.mock.calls.length;
    await poller.pollOnce();
    expect(fetchInbox.mock.calls.length).toBe(before);
  });

  it('wraps the inbox_poll command', async () => {
    const invoke = vi.fn(async () => ok([]));
    expect(await createTauriInboxFetch(invoke as never)()).toEqual(ok([]));
    expect(invoke).toHaveBeenCalledWith('inbox_poll');
  });
});

describe('Inbox screen and Sidebar badge', () => {
  it('renders pending takeovers and ask() questions, opens viewer URL, and shows empty/error states', async () => {
    const onOpenViewer = vi.fn(async () => undefined);
    const onOpenInBrowser = vi.fn(async () => undefined);
    const onRefresh = vi.fn(async () => undefined);

    const items: InboxItem[] = [
      {
        sessionId: 's_takeover',
        kind: 'takeover',
        agentName: 'Linux Worker',
        keyName: 'CI Key',
        createdAt: 1700000000000,
        expiresAt: 1700000600000,
        site: 'aws.amazon.com',
        reason: 'MFA code required',
        mode: 'control',
        viewerUrl: 'https://view.unstuck.sh/s/s_takeover',
      },
      {
        sessionId: 's_question',
        kind: 'question',
        agentName: 'Release Bot',
        keyName: 'Release Key',
        createdAt: 1700000010000,
        expiresAt: 1700000610000,
        site: 'github.com',
        reason: 'Confirmation needed',
        mode: 'question',
        question: 'Deploy v2.1 to production?',
        viewerUrl: 'https://view.unstuck.sh/s/s_question',
      },
      {
        sessionId: 's_approval',
        kind: 'approval',
        agentName: 'SSO Bot',
        keyName: 'SSO Key',
        createdAt: 1700000020000,
        expiresAt: 1700000620000,
        site: 'okta.example',
        reason: 'Approve sign-in',
        mode: 'approval',
        viewerUrl: 'https://view.unstuck.sh/s/s_approval',
      },
    ];

    await render(
      <Inbox
        items={items}
        loading={false}
        error={null}
        onRefresh={onRefresh}
        onOpenViewer={onOpenViewer}
        onOpenInBrowser={onOpenInBrowser}
      />,
    );

    expect(container.textContent).toContain('3 waiting');
    expect(container.textContent).toContain('Linux Worker');
    expect(container.textContent).toContain('aws.amazon.com');
    expect(container.textContent).toContain('MFA code required');
    expect(container.textContent).toContain('Deploy v2.1 to production?');
    expect(container.textContent).toContain('Approval');

    await click(findButton('Refresh'));
    expect(onRefresh).toHaveBeenCalledTimes(1);

    const openButtons = Array.from(container.querySelectorAll('button')).filter(
      (b) => b.textContent?.trim() === 'Open',
    );
    expect(openButtons).toHaveLength(3);
    await click(openButtons[0]!);
    expect(onOpenViewer).toHaveBeenCalledWith('https://view.unstuck.sh/s/s_takeover');

    const browserButtons = Array.from(container.querySelectorAll('button')).filter(
      (b) => b.textContent?.trim() === 'Open in browser',
    );
    await click(browserButtons[1]!);
    expect(onOpenInBrowser).toHaveBeenCalledWith('https://view.unstuck.sh/s/s_question');

    // Action error banner when onOpenViewer throws, plus loading state
    const failingOpen = vi.fn(async () => {
      throw new Error('Origin blocked');
    });
    await act(async () => {
      root!.render(
        <Inbox
          items={[items[0]!]}
          loading={true}
          error={null}
          onRefresh={onRefresh}
          onOpenViewer={failingOpen}
        />,
      );
    });
    expect(findButton('Refreshing…')?.disabled).toBe(true);
    await click(findButton('Open'));
    expect(container.textContent).toContain('Origin blocked');

    // Empty and error states
    await act(async () => {
      root!.render(
        <Inbox
          items={[]}
          loading={false}
          error="Inbox temporarily unavailable"
          onRefresh={onRefresh}
          onOpenViewer={onOpenViewer}
        />,
      );
    });
    expect(container.textContent).toContain('Inbox temporarily unavailable');
    expect(container.textContent).toContain('No pending requests');
  });

  it('cancels a takeover after asking once more, says when it could not, and offers no Cancel for a question', async () => {
    const items = [item('s_1'), item('s_q', { mode: 'question', kind: 'question' })];
    const onRefresh = vi.fn(async () => undefined);
    const onCancel = vi.fn(async (_url: string) => undefined);
    await render(
      <Inbox items={items} loading={false} error={null} onRefresh={onRefresh} onOpenViewer={vi.fn()} onCancel={onCancel} />,
    );
    expect(Array.from(container.querySelectorAll('button')).filter((b) => b.textContent === 'Cancel')).toHaveLength(1);

    await click(findButton('Cancel'));
    await click(findButton('Keep waiting'));
    expect(findButton('Cancel request')).toBeNull();
    expect(onCancel).not.toHaveBeenCalled();

    onCancel.mockRejectedValueOnce(new Error('This request is already over.'));
    await click(findButton('Cancel'));
    await click(findButton('Cancel request'));
    expect(container.textContent).toContain('This request is already over.');

    let ended!: () => void;
    onCancel.mockImplementationOnce(() => new Promise<undefined>((r) => (ended = () => r(undefined))));
    await click(findButton('Cancel'));
    await click(findButton('Cancel request'));
    expect(findButton('Cancelling…')?.disabled).toBe(true);
    expect(onRefresh).not.toHaveBeenCalled();
    await act(async () => ended());
    expect(onCancel).toHaveBeenLastCalledWith(items[0]!.viewerUrl);
    expect(container.textContent).toContain('Cancelled. Agent has been told.');
    expect(onRefresh).toHaveBeenCalled();
  });

  it('Sidebar renders Inbox (N) waiting count badge in Cloud mode and hides Inbox in self-hosted mode', async () => {
    const onSelect = vi.fn();
    await render(
      <Sidebar
        mode="cloud"
        activeTab="overview"
        status="ready"
        computerName="MacBook"
        inboxWaitingCount={2}
        onSelectTab={onSelect}
      />,
    );
    const inboxBtn = findButton(/Inbox/);
    expect(inboxBtn).not.toBeNull();
    expect(inboxBtn!.textContent).toContain('Inbox');
    expect(inboxBtn!.textContent).toContain('(2)');
    expect(container.querySelector('[data-testid="inbox-badge"]')?.textContent).toBe('(2)');

    await act(async () => {
      root!.render(
        <Sidebar
          mode="self-hosted"
          activeTab="overview"
          status="ready"
          computerName="Self Box"
          inboxWaitingCount={5}
          onSelectTab={onSelect}
        />,
      );
    });
    expect(findButton(/Inbox/)).toBeNull();
  });
});

describe('App live Inbox integration', () => {
  function savedSettings() {
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Desktop Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });
    return settingsStore;
  }

  it('polls inbox in Cloud mode, shows Sidebar badge, notifies on new alert, opens viewer URL, and stays hidden in self-hosted mode', async () => {
    const viewerUrl = 'https://view.unstuck.sh/s/sess_live_1#x=desk_live_1.blob';
    const fetchInbox = vi.fn(async () =>
      ok([
        item('sess_live_1', {
          agentName: 'Remote Linux Agent',
          keyName: 'Server Bot',
          reason: '2FA challenge on remote server',
          site: 'console.cloud.google.com',
          viewerUrl,
        }),
      ]),
    );
    const settingsStore = savedSettings();
    const sendNotification = vi.fn(async () => undefined);
    const openViewer = vi.fn(async () => undefined);
    const openExternal = vi.fn(async () => undefined);
    const cancelRequest = vi.fn(async () => undefined);

    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth(CLOUD_SESSION)}
        settingsStore={settingsStore}
        fetchInbox={fetchInbox}
        cloudApiFactory={() => createStubCloudApi()}
        sendNotification={sendNotification}
        openExternal={openExternal}
        cancelRequest={cancelRequest}
        windows={{
          openApprove: vi.fn(async () => undefined),
          openNeedsYou: vi.fn(async () => undefined),
          closeAuxiliary: vi.fn(async () => undefined),
          openViewer,
        }}
        inboxPollIntervalMs={60_000}
      />,
    );

    await act(async () => {
      await new Promise((r) => setTimeout(r, 40));
    });

    expect(container.querySelector('[data-testid="inbox-badge"]')?.textContent).toBe('(1)');
    expect(sendNotification).toHaveBeenCalledWith(
      expect.stringContaining('Remote Linux Agent'),
      expect.stringContaining('console.cloud.google.com'),
    );

    await click(findButton(/Inbox/));
    expect(container.textContent).toContain('2FA challenge on remote server');
    await click(findButton('Refresh'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });
    await click(findButton('Open'));
    expect(openViewer).toHaveBeenCalledWith(viewerUrl);

    await click(findButton('Open in browser'));
    expect(openExternal).toHaveBeenCalledWith(viewerUrl);

    await click(findButton('Cancel'));
    await click(findButton('Cancel request'));
    expect(cancelRequest).toHaveBeenCalledWith(viewerUrl);

    // Fallback: when windows.openViewer is omitted, Open uses openExternal and notifies question alerts
    const qUrl = 'https://view.unstuck.sh/s/sess_q_1';
    const qFetch = vi.fn(async () =>
      ok([item('sess_q_1', { agentName: 'QA Bot', mode: 'question', question: 'Ship release?', site: 'github.com', viewerUrl: qUrl })]),
    );
    const fallbackOpen = vi.fn(async () => undefined);
    const qNotify = vi.fn(async () => undefined);

    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth(CLOUD_SESSION)}
        settingsStore={settingsStore}
        fetchInbox={qFetch}
        cloudApiFactory={() => createStubCloudApi()}
        sendNotification={qNotify}
        openExternal={fallbackOpen}
        inboxPollIntervalMs={60_000}
      />,
    );
    await act(async () => {
      await new Promise((r) => setTimeout(r, 40));
    });
    expect(qNotify).toHaveBeenCalledWith('QA Bot needs you', 'github.com: Ship release?');
    await click(findButton(/Inbox/));
    await click(findButton('Open'));
    expect(fallbackOpen).toHaveBeenCalledWith(qUrl);

    // Self-hosted mode: Inbox tab is hidden and the inbox is NOT polled
    const selfFetch = vi.fn(async () => ok([]));
    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={createFakeAuth(SELF_HOSTED_SESSION)}
        settingsStore={settingsStore}
        fetchInbox={selfFetch}
      />,
    );
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });

    expect(findButton(/Inbox/)).toBeNull();
    expect(selfFetch).not.toHaveBeenCalled();
  });

  it('signs out locally (without removing the desktop) when the inbox poll returns 401', async () => {
    const auth = createFakeAuth(CLOUD_SESSION);
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        auth={auth}
        settingsStore={savedSettings()}
        fetchInbox={async () => ({ status: 401, error: 'unauthorized', items: [], rejectedCount: 0 })}
        cloudApiFactory={() => createStubCloudApi()}
        inboxPollIntervalMs={60_000}
      />,
    );

    await act(async () => {
      await new Promise((r) => setTimeout(r, 40));
    });

    expect(container.textContent).toContain('revoked');
    expect(auth.signOut).toHaveBeenCalledWith(false);
  });
});
