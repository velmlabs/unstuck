import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { sealAlert, type AlertPayload } from '@velmlabs/unstuck-protocol';
import { generateDeviceKeyPair, type SecretStorage } from '../src/auth';
import { createSidecarBridge, type SidecarTransport } from '../src/bridge';
import type { CloudApi } from '../src/cloud-api';
import { createBrowserSettingsStore } from '../src/state';
import { App } from '../src/App';
import { Sidebar } from '../src/components/Sidebar';
import {
  createInboxPoller,
  DEFAULT_VIEW_ORIGIN,
  importDevicePrivateKey,
  validateViewerUrl,
  type InboxItem,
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

function createMemorySecrets(initial: Record<string, string> = {}): SecretStorage {
  const map = new Map(Object.entries(initial));
  return {
    async get(key) {
      return map.get(key) ?? null;
    },
    async set(key, value) {
      map.set(key, value);
    },
    async delete(key) {
      map.delete(key);
    },
    async clearAll() {
      map.clear();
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
    deleteSelf: vi.fn(async () => undefined),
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

describe('createInboxPoller', () => {
  it('polls /api/v1/devices/self/inbox, unseals alerts with P-256 key, deduplicates notifications, and rejects untrusted URLs/bad blobs', async () => {
    const keyPair = await generateDeviceKeyPair();
    const otherKeyPair = await generateDeviceKeyPair();
    const deviceId = 'dev_mac_1';

    const takeoverPayload: AlertPayload = {
      t: 'tok_takeover',
      k: 'key_takeover',
      reason: 'Solve Cloudflare CAPTCHA',
      site: 'billing.stripe.com',
      expiresAt: Date.now() + 600_000,
      mode: 'control',
    };
    const questionPayload: AlertPayload = {
      t: 'tok_question',
      k: 'key_question',
      reason: 'Agent asked a question',
      site: 'github.com',
      expiresAt: Date.now() + 600_000,
      mode: 'question',
      question: 'Should I merge PR #42 to main?',
    };
    const untrustedPayload: AlertPayload = {
      t: 'tok_evil',
      k: 'key_evil',
      reason: 'Phishing attempt',
      site: 'evil.example',
      expiresAt: Date.now() + 600_000,
      mode: 'control',
    };

    const blob1 = await sealAlert(keyPair.publicKey, deviceId, 'sess_1', takeoverPayload);
    const blob2 = await sealAlert(keyPair.publicKey, deviceId, 'sess_2', questionPayload);
    const blobEvil = await sealAlert(keyPair.publicKey, deviceId, 'sess_evil', untrustedPayload);
    const blobWrongKey = await sealAlert(otherKeyPair.publicKey, deviceId, 'sess_wrong', takeoverPayload);

    const fetchFn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      expect(headers.get('authorization')).toBe('Bearer usdt_inbox_token');
      if (url.endsWith('/api/v1/devices/self/inbox')) {
        expect(headers.get('x-unstuck-grant')).toBe('grant_xyz');
        return new Response(
          JSON.stringify({
            account: 'alice@example.com',
            alerts: [
              {
                sessionId: 'sess_1',
                kind: 'takeover',
                agentName: 'Remote CI Agent',
                keyName: 'CI Bot',
                createdAt: 1700000000000,
                expiresAt: takeoverPayload.expiresAt,
                status: 'open',
                blob: blob1,
                viewerUrl: `https://view.unstuck.sh/s/sess_1#x=${deviceId}.${blob1}`,
              },
              {
                sessionId: 'sess_2',
                kind: 'question',
                agentName: 'Deploy Agent',
                keyName: 'Deploy Key',
                createdAt: 1700000005000,
                expiresAt: questionPayload.expiresAt,
                status: 'open',
                blob: blob2,
                viewerUrl: `https://view.unstuck.sh/s/sess_2#x=${deviceId}.${blob2}`,
              },
              {
                sessionId: 'sess_evil',
                kind: 'takeover',
                agentName: 'Attacker',
                keyName: 'Attacker',
                createdAt: 1700000006000,
                expiresAt: untrustedPayload.expiresAt,
                status: 'open',
                blob: blobEvil,
                viewerUrl: 'https://evil.example/s/sess_evil',
              },
              {
                sessionId: 'sess_wrong',
                kind: 'takeover',
                agentName: 'WrongKey',
                keyName: 'WrongKey',
                createdAt: 1700000007000,
                expiresAt: takeoverPayload.expiresAt,
                status: 'open',
                blob: blobWrongKey,
                viewerUrl: `https://view.unstuck.sh/s/sess_wrong#x=${deviceId}.${blobWrongKey}`,
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (url.endsWith('/api/v1/devices/self/alerts/sess_1')) {
        return new Response(JSON.stringify({ keyName: 'CI Bot' }), { status: 200 });
      }
      if (url.endsWith('/api/v1/devices/self/alerts/sess_unknown')) {
        return new Response(JSON.stringify({ error: 'not_sent_by_unstuck' }), { status: 404 });
      }
      return new Response('not found', { status: 404 });
    });

    const onNewAlert = vi.fn();
    const poller = createInboxPoller({
      desktopToken: 'usdt_inbox_token',
      privateKeyJwk: keyPair.privateKeyJwk,
      grant: 'grant_xyz',
      fetchFn: fetchFn as unknown as typeof fetch,
      onNewAlert,
    });

    // Ensure importDevicePrivateKey works directly
    const imported = await importDevicePrivateKey(keyPair.privateKeyJwk);
    expect(imported.type).toBe('private');

    const items = await poller.pollOnce();
    expect(items).toHaveLength(2);
    expect(poller.getState().waitingCount).toBe(2);
    expect(poller.getState().rejectedCount).toBe(2);

    expect(items[0]).toMatchObject({
      sessionId: 'sess_1',
      agentName: 'Remote CI Agent',
      site: 'billing.stripe.com',
      reason: 'Solve Cloudflare CAPTCHA',
      mode: 'control',
    });
    expect(items[1]).toMatchObject({
      sessionId: 'sess_2',
      agentName: 'Deploy Agent',
      site: 'github.com',
      mode: 'question',
      question: 'Should I merge PR #42 to main?',
    });

    // Newly seen alerts notified once
    expect(onNewAlert).toHaveBeenCalledTimes(2);

    // Second poll with same sessions must NOT re-notify
    await poller.pollOnce();
    expect(onNewAlert).toHaveBeenCalledTimes(2);

    // Verify alert sender endpoint
    expect(await poller.verifyAlertSender('sess_1')).toEqual({ keyName: 'CI Bot' });
    expect(await poller.verifyAlertSender('sess_unknown')).toBeNull();
  });

  it('handles 401 unauthorized, non-200 errors, and network failures gracefully', async () => {
    const keyPair = await generateDeviceKeyPair();
    const onUnauthorized = vi.fn();

    let mode: '401' | '500' | 'throw' = '401';
    const fetchFn = vi.fn(async () => {
      if (mode === '401') return new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 });
      if (mode === '500') return new Response(JSON.stringify({ error: 'server_down' }), { status: 500 });
      throw new Error('offline');
    });

    const poller = createInboxPoller({
      desktopToken: 'usdt_err',
      privateKeyJwk: keyPair.privateKeyJwk,
      deviceId: 'dev_1',
      fetchFn: fetchFn as unknown as typeof fetch,
      onUnauthorized,
    });

    await poller.pollOnce();
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
    expect(poller.getState().error).toContain('unauthorized');

    mode = '500';
    await poller.pollOnce();
    expect(poller.getState().error).toContain('server_down');

    mode = 'throw';
    await poller.pollOnce();
    expect(poller.getState().error).toBe('offline');
    expect(await poller.verifyAlertSender('sess_x')).toBeNull();
  });

  it('polls on interval via start()/stop() and handles minimal alert metadata, empty responses, and non-Error throws', async () => {
    const keyPair = await generateDeviceKeyPair();
    const minimalPayload: AlertPayload = {
      t: 't_min',
      k: 'k_min',
      reason: 'Need help',
      site: 'example.com',
      expiresAt: 1700000999000,
    };
    const blob = await sealAlert(keyPair.publicKey, '', 'sess_min', minimalPayload);
    vi.useFakeTimers();

    let call = 0;
    const fetchFn = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input).includes('/self/alerts/')) {
        return new Response(JSON.stringify({}), { status: 200 });
      }
      call += 1;
      if (call === 1) {
        return new Response(
          JSON.stringify({
            alerts: [
              {
                sessionId: 'sess_min',
                createdAt: 1700000000000,
                expiresAt: 1700000999000,
                blob,
                viewerUrl: 'https://view.unstuck.sh/s/sess_min',
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (call === 2) {
        return new Response(JSON.stringify({ alerts: [] }), { status: 200 });
      }
      if (call === 3) {
        return new Response('bad gateway', { status: 502 });
      }
      throw 'string-failure';
    });

    const poller = createInboxPoller({
      desktopToken: 'usdt_int',
      privateKeyJwk: keyPair.privateKeyJwk,
      pollIntervalMs: 1000,
      fetchFn: fetchFn as unknown as typeof fetch,
    });

    const states: number[] = [];
    const off = poller.subscribe((s) => states.push(s.waitingCount));

    poller.start();
    // Idempotent second start
    poller.start();
    await vi.waitFor(() => {
      expect(poller.getState().items).toHaveLength(1);
    });
    expect(poller.getState().items[0]).toMatchObject({
      sessionId: 'sess_min',
      agentName: 'Agent',
      keyName: 'Agent',
      mode: 'control',
      kind: 'control',
    });

    // Interval tick -> empty alerts
    await vi.advanceTimersByTimeAsync(1000);
    await vi.waitFor(() => {
      expect(poller.getState().waitingCount).toBe(0);
    });

    // Interval tick -> 502 non-JSON error
    await vi.advanceTimersByTimeAsync(1000);
    await vi.waitFor(() => {
      expect(poller.getState().error).toContain('502');
    });

    // Interval tick -> non-Error throw
    await vi.advanceTimersByTimeAsync(1000);
    await vi.waitFor(() => {
      expect(poller.getState().error).toBe('Failed to poll inbox');
    });

    // verifyAlertSender returns null when keyName is missing
    expect(await poller.verifyAlertSender('sess_min')).toBeNull();

    poller.stop();
    off();
    expect(states.length).toBeGreaterThan(0);
  });

  it('guards against emitting or notifying after stop() or when overlapping polls resolve out of order', async () => {
    const keyPair = await generateDeviceKeyPair();
    const deviceId = 'dev_guard';
    const payloadOld: AlertPayload = {
      t: 't_old',
      k: 'k_old',
      reason: 'Old alert',
      site: 'old.example',
      expiresAt: Date.now() + 600_000,
      mode: 'control',
    };
    const payloadNew: AlertPayload = {
      t: 't_new',
      k: 'k_new',
      reason: 'New alert',
      site: 'new.example',
      expiresAt: Date.now() + 600_000,
      mode: 'control',
    };
    const blobOld = await sealAlert(keyPair.publicKey, deviceId, 'sess_old', payloadOld);
    const blobNew = await sealAlert(keyPair.publicKey, deviceId, 'sess_new', payloadNew);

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

    const req1 = defer<Response>();
    const req2 = defer<Response>();
    const req3 = defer<Response>();
    const req4 = defer<Response>();
    const queue = [req1, req2, req3, req4];
    const fetchFn = vi.fn(() => queue.shift()!.promise);

    const onNewAlert = vi.fn();
    const onUnauthorized = vi.fn();
    const poller = createInboxPoller({
      desktopToken: 'usdt_guard',
      privateKeyJwk: keyPair.privateKeyJwk,
      deviceId,
      fetchFn: fetchFn as unknown as typeof fetch,
      onNewAlert,
      onUnauthorized,
    });

    // Overlapping polls: start poll 1 (slow) then poll 2 (fast)
    const p1 = poller.pollOnce();
    const p2 = poller.pollOnce();

    req2.resolve(
      new Response(
        JSON.stringify({
          alerts: [
            {
              sessionId: 'sess_new',
              createdAt: 2,
              expiresAt: payloadNew.expiresAt,
              blob: blobNew,
              viewerUrl: `https://view.unstuck.sh/s/sess_new#x=${deviceId}.${blobNew}`,
            },
          ],
        }),
        { status: 200 },
      ),
    );
    await p2;
    expect(poller.getState().items.map((i) => i.sessionId)).toEqual(['sess_new']);
    expect(onNewAlert).toHaveBeenCalledTimes(1);

    // Now poll 1 resolves late — must be ignored
    req1.resolve(
      new Response(
        JSON.stringify({
          alerts: [
            {
              sessionId: 'sess_old',
              createdAt: 1,
              expiresAt: payloadOld.expiresAt,
              blob: blobOld,
              viewerUrl: `https://view.unstuck.sh/s/sess_old#x=${deviceId}.${blobOld}`,
            },
          ],
        }),
        { status: 200 },
      ),
    );
    await p1;
    expect(poller.getState().items.map((i) => i.sessionId)).toEqual(['sess_new']);
    expect(onNewAlert).toHaveBeenCalledTimes(1);

    // Stop while poll 3 (rejects) and poll 4 (resolves) are in flight
    const listener = vi.fn();
    poller.subscribe(listener);
    const p3 = poller.pollOnce();
    const p4 = poller.pollOnce();
    listener.mockClear();

    poller.stop();
    req3.reject(new Error('late network error'));
    req4.resolve(new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 }));
    await Promise.all([p3, p4]);

    expect(listener).not.toHaveBeenCalled();
    expect(onUnauthorized).not.toHaveBeenCalled();

    // Calling pollOnce after stop() is a no-op
    const fetchCountBefore = fetchFn.mock.calls.length;
    await poller.pollOnce();
    expect(fetchFn.mock.calls.length).toBe(fetchCountBefore);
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
  it('polls inbox in Cloud mode, shows Sidebar badge, notifies on new alert, opens viewer URL, and stays hidden in self-hosted mode', async () => {
    const keyPair = await generateDeviceKeyPair();
    const deviceId = 'desk_live_1';
    const payload: AlertPayload = {
      t: 't_live',
      k: 'k_live',
      reason: '2FA challenge on remote server',
      site: 'console.cloud.google.com',
      expiresAt: Date.now() + 600_000,
      mode: 'control',
    };
    const blob = await sealAlert(keyPair.publicKey, deviceId, 'sess_live_1', payload);
    const viewerUrl = `https://view.unstuck.sh/s/sess_live_1#x=${deviceId}.${blob}`;

    const fetchFn = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input).endsWith('/api/v1/devices/self/inbox')) {
        return new Response(
          JSON.stringify({
            account: 'kresna@example.com',
            alerts: [
              {
                sessionId: 'sess_live_1',
                kind: 'takeover',
                agentName: 'Remote Linux Agent',
                keyName: 'Server Bot',
                createdAt: Date.now(),
                expiresAt: payload.expiresAt,
                status: 'open',
                blob,
                viewerUrl,
              },
            ],
          }),
          { status: 200 },
        );
      }
      return new Response('{}', { status: 200 });
    });

    const secrets = createMemorySecrets({
      mode: 'cloud',
      'relay-url': 'wss://relay.unstuck.sh',
      'desktop-token': 'usdt_live_1',
      'user-session-token': 'uss_live_1',
      'private-key-jwk': JSON.stringify(keyPair.privateKeyJwk),
    });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Desktop Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    const sendNotification = vi.fn(async () => undefined);
    const openViewer = vi.fn(async () => undefined);
    const openExternal = vi.fn(async () => undefined);

    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        secrets={secrets}
        settingsStore={settingsStore}
        fetchFn={fetchFn as unknown as typeof fetch}
        cloudApiFactory={() => createStubCloudApi()}
        sendNotification={sendNotification}
        openExternal={openExternal}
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

    // Badge shows (1) and desktop notification fired
    expect(container.querySelector('[data-testid="inbox-badge"]')?.textContent).toBe('(1)');
    expect(sendNotification).toHaveBeenCalledWith(
      expect.stringContaining('Remote Linux Agent'),
      expect.stringContaining('console.cloud.google.com'),
    );

    // Navigate to Inbox tab, refresh, and click Open -> invokes origin-locked openViewer
    await click(findButton(/Inbox/));
    expect(container.textContent).toContain('2FA challenge on remote server');
    await click(findButton('Refresh'));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });
    await click(findButton('Open'));
    expect(openViewer).toHaveBeenCalledWith(viewerUrl);

    // Click Open in browser -> invokes openExternal
    await click(findButton('Open in browser'));
    expect(openExternal).toHaveBeenCalledWith(viewerUrl);

    // Fallback: when windows.openViewer is omitted, Open uses openExternal and notifies question alerts
    const qPayload: AlertPayload = {
      t: 't_q',
      k: 'k_q',
      reason: 'Confirm action',
      site: 'github.com',
      expiresAt: Date.now() + 600_000,
      mode: 'question',
      question: 'Ship release?',
    };
    const qBlob = await sealAlert(keyPair.publicKey, deviceId, 'sess_q_1', qPayload);
    const qUrl = `https://view.unstuck.sh/s/sess_q_1#x=${deviceId}.${qBlob}`;
    const qFetch = vi.fn(async () =>
      new Response(
        JSON.stringify({
          alerts: [
            {
              sessionId: 'sess_q_1',
              kind: 'question',
              agentName: 'QA Bot',
              keyName: 'QA Key',
              createdAt: Date.now(),
              expiresAt: qPayload.expiresAt,
              blob: qBlob,
              viewerUrl: qUrl,
            },
          ],
        }),
        { status: 200 },
      ),
    );
    const fallbackOpen = vi.fn(async () => undefined);
    const qNotify = vi.fn(async () => undefined);

    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        secrets={secrets}
        settingsStore={settingsStore}
        fetchFn={qFetch as unknown as typeof fetch}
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

    // Self-hosted mode: Inbox tab is hidden and inbox endpoint is NOT polled
    const selfFetch = vi.fn(async () => new Response('{}', { status: 200 }));
    const selfSecrets = createMemorySecrets({
      mode: 'self-hosted',
      'relay-url': 'wss://relay.self.test',
      'desktop-token': 'usdt_self',
      'private-key-jwk': JSON.stringify(keyPair.privateKeyJwk),
    });

    act(() => {
      root?.unmount();
    });
    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        secrets={selfSecrets}
        settingsStore={settingsStore}
        fetchFn={selfFetch as unknown as typeof fetch}
      />,
    );
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });

    expect(findButton(/Inbox/)).toBeNull();
    expect(selfFetch).not.toHaveBeenCalled();
  });

  it('revokes auth and resets inbox state when inbox poll returns 401', async () => {
    const keyPair = await generateDeviceKeyPair();
    const fetch401 = vi.fn(async () => new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 }));
    const secrets = createMemorySecrets({
      mode: 'cloud',
      'relay-url': 'wss://relay.unstuck.sh',
      'desktop-token': 'usdt_revoked',
      'user-session-token': 'uss_revoked',
      'private-key-jwk': JSON.stringify(keyPair.privateKeyJwk),
    });
    const settingsStore = createBrowserSettingsStore();
    settingsStore.save({
      computerName: 'Desktop Mac',
      startAtLogin: false,
      askEveryConnect: true,
      allowPrivate: false,
      allowedKeys: [],
      firstRunDone: true,
    });

    await render(
      <App
        bridge={createSidecarBridge(createFakeTransport())}
        secrets={secrets}
        settingsStore={settingsStore}
        fetchFn={fetch401 as unknown as typeof fetch}
        cloudApiFactory={() => createStubCloudApi()}
        inboxPollIntervalMs={60_000}
      />,
    );

    await act(async () => {
      await new Promise((r) => setTimeout(r, 40));
    });

    expect(container.textContent).toContain('revoked');
    expect(await secrets.get('desktop-token')).toBeNull();
  });
});
