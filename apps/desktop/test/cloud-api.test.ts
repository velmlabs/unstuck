import { describe, expect, it, vi } from 'vitest';
import { AuthRevokedError, createCloudApi } from '../src/cloud-api';

describe('createCloudApi', () => {
  it('sends Bearer userSessionToken across all Cloud management endpoints', async () => {
    const calls: Array<{ url: string; method: string; auth: string | null; body: string | null }> = [];
    const fetchFn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      const url = String(input);
      const method = init?.method ?? 'GET';
      calls.push({ url, method, auth: headers.get('authorization'), body: init?.body ? String(init.body) : null });

      if (url.includes('/api/v1/history/stats')) {
        return new Response(
          JSON.stringify({
            days: 30,
            started: true,
            totals: { takeovers: 12, opened: 10, notOpened: 2, running: 0 },
            medianOpenedMs: 4200,
            daily: [{ date: '2026-12-01', opened: 2, notOpened: 0 }],
            byKey: [{ keyId: 'k1', keyName: 'Claude', takeovers: 12, opened: 10 }],
          }),
          { status: 200 },
        );
      }
      if (url.includes('/api/v1/history')) {
        return new Response(
          JSON.stringify({
            takeovers: [
              {
                sessionId: 's1',
                openedAt: 1700000000000,
                keyId: 'k1',
                keyName: 'Claude',
                state: 'opened',
                durationMs: 3000,
                charge: 'free',
                alerts: [],
              },
            ],
            next: 'cursor_2',
            retentionDays: 30,
          }),
          { status: 200 },
        );
      }
      if (url.endsWith('/api/v1/keys') && method === 'GET') {
        return new Response(
          JSON.stringify({
            keys: [
              {
                id: 'k1',
                name: 'Claude',
                prefix: 'usk_1234',
                createdAt: 1700000000000,
                lastUsedAt: null,
                revokedAt: null,
                canAlert: true,
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (url.endsWith('/api/v1/keys') && method === 'POST') {
        return new Response(JSON.stringify({ id: 'k2', key: 'usk_secret_new' }), { status: 201 });
      }
      if (url.includes('/api/v1/keys/k1') && method === 'PATCH') {
        return new Response(JSON.stringify({ id: 'k1', canAlert: false }), { status: 200 });
      }
      if (url.includes('/api/v1/keys/k1') && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/api/v1/billing')) {
        return new Response(
          JSON.stringify({
            month: '2026-12',
            freeUsed: 3,
            freeLimit: 20,
            credits: 500,
            purchases: [],
            recent: [],
            plan: 'pro',
            subscriptionStatus: 'active',
            emailsUsed: 5,
            emailQuota: 500,
            relayUsage: { bytes: 1024 * 1024 * 512, capBytes: 50 * 1024 * 1024 * 1024 },
          }),
          { status: 200 },
        );
      }
      if (url.endsWith('/api/v1/billing/checkout')) {
        return new Response(JSON.stringify({ url: 'https://polar.sh/checkout/p500' }), { status: 200 });
      }
      if (url.endsWith('/api/v1/billing/plan-checkout')) {
        return new Response(JSON.stringify({ url: 'https://polar.sh/checkout/pro' }), { status: 200 });
      }
      if (url.endsWith('/api/v1/billing/portal')) {
        return new Response(JSON.stringify({ url: 'https://polar.sh/portal/1' }), { status: 200 });
      }
      if (url.endsWith('/api/v1/desktop/self') && method === 'PATCH') {
        return new Response(JSON.stringify({ id: 'd1', name: 'New Name' }), { status: 200 });
      }
      if (url.endsWith('/api/v1/desktop/self') && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      return new Response('not found', { status: 404 });
    });

    const api = createCloudApi({
      token: 'uss_session_123',
      baseUrl: 'https://unstuck.sh',
      fetchFn: fetchFn as unknown as typeof fetch,
    });

    const stats = await api.getHistoryStats(-420);
    expect(stats.totals.takeovers).toBe(12);

    const hist = await api.getHistory({ key: 'k1', state: 'opened', before: 'c1' });
    expect(hist.takeovers).toHaveLength(1);
    expect(hist.next).toBe('cursor_2');

    const keys = await api.listKeys();
    expect(keys[0]?.name).toBe('Claude');

    const created = await api.createKey('Cursor');
    expect(created.key).toBe('usk_secret_new');

    await api.updateKey('k1', { canAlert: false });
    await api.revokeKey('k1');

    const billing = await api.getBilling();
    expect(billing.credits).toBe(500);
    expect(await api.startCheckout('p500')).toBe('https://polar.sh/checkout/p500');
    expect(await api.startPlanCheckout('pro')).toBe('https://polar.sh/checkout/pro');
    expect(await api.getPortalUrl()).toBe('https://polar.sh/portal/1');

    const renamed = await api.renameSelf('New Name');
    expect(renamed.name).toBe('New Name');

    await api.deleteSelf('usdt_desktop_tok');

    // Every call except deleteSelf uses Bearer userSessionToken; deleteSelf uses Bearer desktopToken
    for (const c of calls.slice(0, -1)) {
      expect(c.auth).toBe('Bearer uss_session_123');
    }
    expect(calls[calls.length - 1]?.auth).toBe('Bearer usdt_desktop_tok');
  });

  it('throws AuthRevokedError and triggers onUnauthorized on 401', async () => {
    const onUnauthorized = vi.fn();
    const fetchFn = vi.fn(async () => new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 }));
    const api = createCloudApi({
      token: 'uss_expired',
      fetchFn: fetchFn as unknown as typeof fetch,
      onUnauthorized,
    });

    await expect(api.listKeys()).rejects.toBeInstanceOf(AuthRevokedError);
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
  });

  it('throws descriptive errors on non-OK responses', async () => {
    const fetchFn = vi.fn(async () => new Response(JSON.stringify({ error: 'key_limit' }), { status: 409 }));
    const api = createCloudApi({
      token: 'uss_ok',
      fetchFn: fetchFn as unknown as typeof fetch,
    });

    await expect(api.createKey('Overflow')).rejects.toThrow(/key_limit/);

    const emptyUrlApi = createCloudApi({
      token: 'uss_ok',
      fetchFn: vi.fn(async () => new Response(JSON.stringify({}), { status: 200 })) as unknown as typeof fetch,
    });
    await expect(emptyUrlApi.startCheckout('p500')).rejects.toThrow(/checkout_failed/);
    await expect(emptyUrlApi.startPlanCheckout('basic')).rejects.toThrow(/checkout_failed/);
    expect(await emptyUrlApi.getPortalUrl()).toBeNull();

    const plainErrApi = createCloudApi({
      token: 'uss_ok',
      fetchFn: vi.fn(async () => new Response('boom', { status: 500 })) as unknown as typeof fetch,
    });
    await expect(plainErrApi.getBilling()).rejects.toThrow(/500/);
  });
});
