import { describe, expect, it, vi } from 'vitest';
import { AuthRevokedError, createCloudApi, createTauriCloudTransport, type CloudTransport } from '../src/cloud-api';

// Runs the client against fetch-style fakes: Rust returns `{ status, body }`.
function transportFrom(fetchFn: (input: string, init: RequestInit) => Promise<Response>): CloudTransport {
  return async (method, path, body) => {
    const res = await fetchFn(`https://unstuck.sh${path}`, {
      method,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    return { status: res.status, body: await res.json().catch(() => null) };
  };
}

describe('createCloudApi', () => {
  it('calls the Cloud management routes through the Rust transport', async () => {
    const calls: Array<{ url: string; method: string; body: string | null }> = [];
    const fetchFn = vi.fn(async (input: string, init: RequestInit) => {
      const url = input;
      const method = init.method ?? 'GET';
      calls.push({ url, method, body: init.body ? String(init.body) : null });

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
      return new Response('not found', { status: 404 });
    });

    const api = createCloudApi({ transport: transportFrom(fetchFn) });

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

    expect(calls.map((c) => `${c.method} ${c.url.replace('https://unstuck.sh', '')}`)).toEqual([
      'GET /api/v1/history/stats?tz=-420',
      'GET /api/v1/history?before=c1&key=k1&state=opened',
      'GET /api/v1/keys',
      'POST /api/v1/keys',
      'PATCH /api/v1/keys/k1',
      'DELETE /api/v1/keys/k1',
      'GET /api/v1/billing',
      'POST /api/v1/billing/checkout',
      'POST /api/v1/billing/plan-checkout',
      'GET /api/v1/billing/portal',
      'PATCH /api/v1/desktop/self',
    ]);
    expect(calls[3]?.body).toBe(JSON.stringify({ name: 'Cursor' }));
  });

  it('throws AuthRevokedError and triggers onUnauthorized on 401', async () => {
    const onUnauthorized = vi.fn();
    const api = createCloudApi({
      transport: async () => ({ status: 401, body: { error: 'unauthorized' } }),
      onUnauthorized,
    });

    await expect(api.listKeys()).rejects.toBeInstanceOf(AuthRevokedError);
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
  });

  it('throws descriptive errors on non-OK responses', async () => {
    const api = createCloudApi({ transport: async () => ({ status: 409, body: { error: 'key_limit' } }) });

    await expect(api.createKey('Overflow')).rejects.toThrow(/key_limit/);

    const emptyUrlApi = createCloudApi({ transport: async () => ({ status: 200, body: {} }) });
    await expect(emptyUrlApi.startCheckout('p500')).rejects.toThrow(/checkout_failed/);
    await expect(emptyUrlApi.startPlanCheckout('basic')).rejects.toThrow(/checkout_failed/);
    expect(await emptyUrlApi.getPortalUrl()).toBeNull();

    const plainErrApi = createCloudApi({ transport: async () => ({ status: 500, body: 'boom' }) });
    await expect(plainErrApi.getBilling()).rejects.toThrow(/500/);

    const nullBodyApi = createCloudApi({ transport: async () => ({ status: 200, body: null }) });
    expect(await nullBodyApi.getPortalUrl()).toBeNull();
  });

  it('wraps the cloud_request command', async () => {
    const invoke = vi.fn(async () => ({ status: 200, body: { keys: [] } }));
    const transport = createTauriCloudTransport(invoke as never);
    expect(await transport('GET', '/api/v1/keys')).toEqual({ status: 200, body: { keys: [] } });
    await transport('POST', '/api/v1/keys', { name: 'x' });
    expect(invoke).toHaveBeenCalledWith('cloud_request', { method: 'GET', path: '/api/v1/keys', body: null });
    expect(invoke).toHaveBeenCalledWith('cloud_request', { method: 'POST', path: '/api/v1/keys', body: { name: 'x' } });
  });
});
