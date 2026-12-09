import { describe, it, expect, vi } from 'vitest';
import { PassThrough } from 'node:stream';
import { PipeCdp } from '../../src/desktop/pipe-cdp';
import type { LaunchedDesktopChrome } from '../../src/desktop/chrome';
import {
  clearProfileSite,
  clearProfileSiteByPath,
  inspectProfileSites,
  listProfileSites,
  normalizeCookieDomain,
  type CookieCdpClient,
} from '../../src/desktop/cookies';

interface StoredCookie {
  name: string;
  domain: string;
  path?: string;
}

function createFakeCookieCdp(initialCookies: StoredCookie[]) {
  let cookies = initialCookies.map((c) => ({ ...c }));
  const calls: Array<{ method: string; params?: any }> = [];

  const client: CookieCdpClient = {
    async send<T = unknown>(method: string, params?: any): Promise<T> {
      calls.push({ method, params });
      if (method === 'Storage.getCookies') {
        return { cookies: cookies.map((c) => ({ ...c })) } as T;
      }
      if (method === 'Network.deleteCookies') {
        cookies = cookies.filter(
          (c) =>
            !(
              c.name === params.name &&
              c.domain === params.domain &&
              (params.path === undefined || c.path === params.path)
            ),
        );
        return {} as T;
      }
      if (method === 'Storage.clearDataForOrigin') {
        return {} as T;
      }
      throw new Error(`unexpected CDP method: ${method}`);
    },
  };

  return {
    client,
    calls,
    getCookies: () => cookies.map((c) => ({ ...c })),
  };
}

function createFakePipeChrome(initialCookies: StoredCookie[]) {
  const toChrome = new PassThrough();
  const fromChrome = new PassThrough();
  const fake = createFakeCookieCdp(initialCookies);

  let buf = Buffer.alloc(0);
  toChrome.on('data', (chunk: Buffer) => {
    buf = Buffer.concat([buf, chunk]);
    let idx: number;
    while ((idx = buf.indexOf(0)) !== -1) {
      const frame = buf.subarray(0, idx).toString('utf8');
      buf = buf.subarray(idx + 1);
      if (!frame) continue;
      const req = JSON.parse(frame);
      void fake.client
        .send(req.method, req.params)
        .then((result) => {
          fromChrome.write(`${JSON.stringify({ id: req.id, result })}\0`);
        })
        .catch((err: Error) => {
          fromChrome.write(`${JSON.stringify({ id: req.id, error: { message: err.message } })}\0`);
        });
    }
  });

  const cdp = new PipeCdp(toChrome, fromChrome);
  const closeSpy = vi.fn(async () => {
    fromChrome.end();
    toChrome.end();
  });
  const launched: LaunchedDesktopChrome = { cdp, pid: 4242, close: closeSpy };

  return { launched, fake, closeSpy, toChrome, fromChrome };
}

describe('cookies', () => {
  it('normalizes cookie domains by stripping leading dots, whitespace, and lowercasing', () => {
    expect(normalizeCookieDomain('.GitHub.com')).toBe('github.com');
    expect(normalizeCookieDomain('  ..Example.ORG  ')).toBe('example.org');
    expect(normalizeCookieDomain('linear.app')).toBe('linear.app');
    expect(normalizeCookieDomain('...')).toBe('');
  });

  it('lists site domains grouped by normalized domain with cookie counts sorted alphabetically', async () => {
    const fake = createFakeCookieCdp([
      { name: 'session', domain: '.github.com', path: '/' },
      { name: 'logged_in', domain: 'github.com', path: '/' },
      { name: 'theme', domain: '.GITHUB.COM', path: '/' },
      { name: 'sid', domain: 'linear.app', path: '/' },
      { name: 'auth', domain: '.accounts.google.com', path: '/' },
      { name: 'ignored', domain: '...', path: '/' },
    ]);

    const sites = await listProfileSites(fake.client);
    expect(sites).toEqual([
      { domain: 'accounts.google.com', cookieCount: 1 },
      { domain: 'github.com', cookieCount: 3 },
      { domain: 'linear.app', cookieCount: 1 },
    ]);
  });

  it('clears cookies and origin storage for one domain without affecting other domains', async () => {
    const fake = createFakeCookieCdp([
      { name: 'session', domain: '.github.com', path: '/' },
      { name: 'user', domain: 'github.com', path: '/app' },
      { name: 'api_tok', domain: 'api.github.com', path: '/' },
      { name: 'sid', domain: '.linear.app', path: '/' },
    ]);

    await clearProfileSite(fake.client, '.GitHub.com');

    // Only github.com / .github.com cookies were deleted
    expect(fake.getCookies()).toEqual([
      { name: 'api_tok', domain: 'api.github.com', path: '/' },
      { name: 'sid', domain: '.linear.app', path: '/' },
    ]);

    // Origin storage cleared for both https and http origins of github.com only
    const clearOriginCalls = fake.calls.filter((c) => c.method === 'Storage.clearDataForOrigin');
    expect(clearOriginCalls).toEqual([
      { method: 'Storage.clearDataForOrigin', params: { origin: 'https://github.com', storageTypes: 'all' } },
      { method: 'Storage.clearDataForOrigin', params: { origin: 'http://github.com', storageTypes: 'all' } },
    ]);

    const remaining = await listProfileSites(fake.client);
    expect(remaining).toEqual([
      { domain: 'api.github.com', cookieCount: 1 },
      { domain: 'linear.app', cookieCount: 1 },
    ]);
  });

  it('rejects clearing an empty domain', async () => {
    const fake = createFakeCookieCdp([]);
    await expect(clearProfileSite(fake.client, '  ...  ')).rejects.toThrow(/domain/i);
  });

  it('reuses active CDP connection for an active profile without launching headless Chrome', async () => {
    const fake = createFakeCookieCdp([
      { name: 'a', domain: '.stripe.com', path: '/' },
      { name: 'b', domain: 'vercel.com', path: '/' },
    ]);
    const launchChrome = vi.fn();
    const findBrowser = vi.fn();

    const sites = await inspectProfileSites({
      profileDir: '/tmp/profiles/agent',
      downloadsDir: '/tmp/downloads',
      activeCdp: fake.client,
      findBrowser,
      launchChrome,
    });
    expect(sites).toEqual([
      { domain: 'stripe.com', cookieCount: 1 },
      { domain: 'vercel.com', cookieCount: 1 },
    ]);
    expect(launchChrome).not.toHaveBeenCalled();
    expect(findBrowser).not.toHaveBeenCalled();

    const afterClear = await clearProfileSiteByPath({
      profileDir: '/tmp/profiles/agent',
      downloadsDir: '/tmp/downloads',
      domain: 'stripe.com',
      activeCdp: fake.client,
      findBrowser,
      launchChrome,
    });
    expect(afterClear).toEqual([{ domain: 'vercel.com', cookieCount: 1 }]);
    expect(launchChrome).not.toHaveBeenCalled();
  });

  it('launches headless Chrome over pipe for an idle profile and closes it immediately after', async () => {
    const pipeChrome = createFakePipeChrome([
      { name: 's1', domain: '.notion.so', path: '/' },
      { name: 's2', domain: 'slack.com', path: '/' },
    ]);
    const findBrowser = vi.fn(() => ({ path: '/usr/bin/chrome', kind: 'chrome' as const }));
    const launchChrome = vi.fn(async () => pipeChrome.launched);

    const sites = await inspectProfileSites({
      profileDir: '/tmp/profiles/work',
      downloadsDir: '/tmp/downloads',
      activeCdp: null,
      findBrowser,
      launchChrome,
    });

    expect(launchChrome).toHaveBeenCalledWith({
      browserPath: '/usr/bin/chrome',
      profileDir: '/tmp/profiles/work',
      downloadsDir: '/tmp/downloads',
      headless: true,
    });
    expect(sites).toEqual([
      { domain: 'notion.so', cookieCount: 1 },
      { domain: 'slack.com', cookieCount: 1 },
    ]);
    expect(pipeChrome.closeSpy).toHaveBeenCalledTimes(1);

    // Clear one site on an idle profile
    const pipeChrome2 = createFakePipeChrome([
      { name: 's1', domain: '.notion.so', path: '/' },
      { name: 's2', domain: 'slack.com', path: '/' },
    ]);
    const launchChrome2 = vi.fn(async () => pipeChrome2.launched);

    const remaining = await clearProfileSiteByPath({
      profileDir: '/tmp/profiles/work',
      downloadsDir: '/tmp/downloads',
      domain: 'notion.so',
      activeCdp: null,
      findBrowser,
      launchChrome: launchChrome2,
    });

    expect(remaining).toEqual([{ domain: 'slack.com', cookieCount: 1 }]);
    expect(pipeChrome2.closeSpy).toHaveBeenCalledTimes(1);
  });

  it('throws chrome_missing when idle profile cannot find a browser', async () => {
    await expect(
      inspectProfileSites({
        profileDir: '/tmp/profiles/idle',
        downloadsDir: '/tmp/downloads',
        activeCdp: null,
        findBrowser: () => null,
      }),
    ).rejects.toThrow('chrome_missing');
  });

  it('rejects cleanly when PipeCdp returns a CDP error, ignores unrelated messages, or fails on closed pipe', async () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const pipe = new PipeCdp(toChrome, fromChrome);

    toChrome.once('data', (chunk: Buffer) => {
      const req = JSON.parse(chunk.toString('utf8').replace(/\0$/, ''));
      // Unrelated event and unrelated response id are ignored
      fromChrome.write(`${JSON.stringify({ method: 'Target.targetCreated' })}\0`);
      fromChrome.write(`${JSON.stringify({ id: 999, result: {} })}\0`);
      fromChrome.write(`${JSON.stringify({ id: req.id, error: { message: 'cdp boom' } })}\0`);
    });
    await expect(listProfileSites(pipe)).rejects.toThrow('cdp boom');

    // CDP error object without message field falls back to JSON
    toChrome.once('data', (chunk: Buffer) => {
      const req = JSON.parse(chunk.toString('utf8').replace(/\0$/, ''));
      fromChrome.write(`${JSON.stringify({ id: req.id, error: { code: -32000 } })}\0`);
    });
    await expect(listProfileSites(pipe)).rejects.toThrow('-32000');

    // Pipe closed mid-command
    const toChrome2 = new PassThrough();
    const fromChrome2 = new PassThrough();
    const pipe2 = new PipeCdp(toChrome2, fromChrome2);
    toChrome2.once('data', () => {
      fromChrome2.end();
    });
    await expect(listProfileSites(pipe2)).rejects.toThrow(/closed/i);

    // Pipe already closed before send() triggers onClose synchronously
    await expect(listProfileSites(pipe2)).rejects.toThrow(/closed/i);

    // Pipe whose send() throws synchronously (both Error and non-Error) rejects cleanly
    const throwingPipe = {
      onMessage: () => () => {},
      onClose: () => () => {},
      send: () => {
        throw new Error('write failed');
      },
    } as unknown as PipeCdp;
    await expect(listProfileSites(throwingPipe)).rejects.toThrow('write failed');

    const throwingStringPipe = {
      onMessage: () => () => {},
      onClose: () => () => {},
      send: () => {
        throw 'string failure';
      },
    } as unknown as PipeCdp;
    await expect(listProfileSites(throwingStringPipe)).rejects.toThrow('string failure');
  });

  it('handles empty/missing cookies array and cookies without path', async () => {
    const emptyClient: CookieCdpClient = {
      async send<T = unknown>(method: string): Promise<T> {
        if (method === 'Storage.getCookies') return {} as T;
        return {} as T;
      },
    };
    expect(await listProfileSites(emptyClient)).toEqual([]);
    await expect(clearProfileSite(emptyClient, 'example.com')).resolves.toBeUndefined();

    const fake = createFakeCookieCdp([{ name: 'no_path', domain: 'example.com' }]);
    await clearProfileSite(fake.client, 'example.com');
    expect(fake.calls).toContainEqual({
      method: 'Network.deleteCookies',
      params: { name: 'no_path', domain: 'example.com' },
    });
    expect(fake.getCookies()).toEqual([]);
  });

  it('falls back cleanly to Storage.clearDataForOrigin when Network.deleteCookies returns -32601 on browser-level CDP', async () => {
    const calls: Array<{ method: string; params?: any }> = [];
    const browserLevelClient: CookieCdpClient = {
      async send<T = unknown>(method: string, params?: any): Promise<T> {
        calls.push({ method, params });
        if (method === 'Storage.getCookies') {
          return {
            cookies: [
              { name: 'session', domain: '.github.com', path: '/' },
              { name: 'logged_in', domain: 'github.com', path: '/' },
            ],
          } as T;
        }
        if (method === 'Network.deleteCookies') {
          const err = new Error("'Network.deleteCookies' wasn't found") as Error & { code?: number };
          err.code = -32601;
          throw err;
        }
        if (method === 'Storage.clearDataForOrigin') {
          return {} as T;
        }
        throw new Error(`unexpected CDP method: ${method}`);
      },
    };

    await expect(clearProfileSite(browserLevelClient, 'github.com')).resolves.toBeUndefined();

    // Stops attempting Network.deleteCookies after first -32601 and still clears both origins
    expect(calls.filter((c) => c.method === 'Network.deleteCookies')).toHaveLength(1);
    expect(calls.filter((c) => c.method === 'Storage.clearDataForOrigin')).toEqual([
      { method: 'Storage.clearDataForOrigin', params: { origin: 'https://github.com', storageTypes: 'all' } },
      { method: 'Storage.clearDataForOrigin', params: { origin: 'http://github.com', storageTypes: 'all' } },
    ]);

    // Also handles message-only "wasn't found" and string "-32601" errors without a numeric code
    const messageOnlyCalls: Array<{ method: string; params?: any }> = [];
    const messageOnlyClient: CookieCdpClient = {
      async send<T = unknown>(method: string, params?: any): Promise<T> {
        messageOnlyCalls.push({ method, params });
        if (method === 'Storage.getCookies') {
          return { cookies: [{ name: 'sid', domain: 'linear.app', path: '/' }] } as T;
        }
        if (method === 'Network.deleteCookies') {
          throw new Error("'Network.deleteCookies' wasn't found");
        }
        return {} as T;
      },
    };
    await expect(clearProfileSite(messageOnlyClient, 'linear.app')).resolves.toBeUndefined();
    expect(messageOnlyCalls.filter((c) => c.method === 'Storage.clearDataForOrigin')).toEqual([
      { method: 'Storage.clearDataForOrigin', params: { origin: 'https://linear.app', storageTypes: 'all' } },
      { method: 'Storage.clearDataForOrigin', params: { origin: 'http://linear.app', storageTypes: 'all' } },
    ]);

    const stringCodeClient: CookieCdpClient = {
      async send<T = unknown>(method: string): Promise<T> {
        if (method === 'Storage.getCookies') {
          return { cookies: [{ name: 'sid', domain: 'linear.app', path: '/' }] } as T;
        }
        if (method === 'Network.deleteCookies') {
          throw '-32601';
        }
        return {} as T;
      },
    };
    await expect(clearProfileSite(stringCodeClient, 'linear.app')).resolves.toBeUndefined();

    // Also handles -32601 returned as a PipeCdp error response
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const pipe = new PipeCdp(toChrome, fromChrome);
    const pipeMethods: string[] = [];
    let buf = Buffer.alloc(0);
    toChrome.on('data', (chunk: Buffer) => {
      buf = Buffer.concat([buf, chunk]);
      let idx: number;
      while ((idx = buf.indexOf(0)) !== -1) {
        const frame = buf.subarray(0, idx).toString('utf8');
        buf = buf.subarray(idx + 1);
        if (!frame) continue;
        const req = JSON.parse(frame);
        pipeMethods.push(req.method);
        if (req.method === 'Storage.getCookies') {
          fromChrome.write(
            `${JSON.stringify({ id: req.id, result: { cookies: [{ name: 's', domain: 'pipe.test', path: '/' }] } })}\0`,
          );
        } else if (req.method === 'Network.deleteCookies') {
          fromChrome.write(
            `${JSON.stringify({ id: req.id, error: { code: -32601, message: "'Network.deleteCookies' wasn't found" } })}\0`,
          );
        } else {
          fromChrome.write(`${JSON.stringify({ id: req.id, result: {} })}\0`);
        }
      }
    });
    await expect(clearProfileSite(pipe, 'pipe.test')).resolves.toBeUndefined();
    expect(pipeMethods).toEqual([
      'Storage.getCookies',
      'Network.deleteCookies',
      'Storage.clearDataForOrigin',
      'Storage.clearDataForOrigin',
    ]);

    // Non--32601 errors from Network.deleteCookies still propagate
    const failingClient: CookieCdpClient = {
      async send<T = unknown>(method: string): Promise<T> {
        if (method === 'Storage.getCookies') {
          return { cookies: [{ name: 'sid', domain: 'linear.app', path: '/' }] } as T;
        }
        throw new Error('target crashed');
      },
    };
    await expect(clearProfileSite(failingClient, 'linear.app')).rejects.toThrow('target crashed');
  });

  it('uses distinct CDP request IDs across concurrent PipeCdp client calls on the same PipeCdp', async () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const pipe = new PipeCdp(toChrome, fromChrome);

    const seenReqs: Array<{ id: number; method: string }> = [];
    let buf = Buffer.alloc(0);
    toChrome.on('data', (chunk: Buffer) => {
      buf = Buffer.concat([buf, chunk]);
      let idx: number;
      while ((idx = buf.indexOf(0)) !== -1) {
        const frame = buf.subarray(0, idx).toString('utf8');
        buf = buf.subarray(idx + 1);
        if (!frame) continue;
        seenReqs.push(JSON.parse(frame));
      }
      if (seenReqs.length === 2) {
        // Reply out of order to confirm each call correlates strictly on its unique id
        const [first, second] = seenReqs;
        if (first && second) {
          fromChrome.write(
            `${JSON.stringify({ id: second.id, result: { cookies: [{ name: 'b', domain: 'second.test' }] } })}\0`,
          );
          fromChrome.write(
            `${JSON.stringify({ id: first.id, result: { cookies: [{ name: 'a', domain: 'first.test' }] } })}\0`,
          );
        }
      }
    });

    const [res1, res2] = await Promise.all([listProfileSites(pipe), listProfileSites(pipe)]);
    expect(seenReqs).toHaveLength(2);
    expect(seenReqs[0]?.id).toBeTypeOf('number');
    expect(seenReqs[1]?.id).toBeTypeOf('number');
    expect(seenReqs[0]?.id).not.toBe(seenReqs[1]?.id);
    expect(res1).toEqual([{ domain: 'first.test', cookieCount: 1 }]);
    expect(res2).toEqual([{ domain: 'second.test', cookieCount: 1 }]);
  });
});
