import { describe, expect, it, vi } from 'vitest';
import {
  AuthStateMismatchError,
  CLOUD_ORIGIN,
  b64urlEncode,
  clearStoredSession,
  computePkceChallenge,
  createPkceSession,
  createTauriSecretStorage,
  exchangeCloudAuth,
  generateDeviceKeyPair,
  loadStoredSession,
  pairSelfHostedRelay,
  parseAuthCallback,
  relayHttpOrigin,
  relayWsUrl,
  resolveCloudOrigin,
  type SecretStorage,
} from '../src/auth';

function createMemorySecrets(): SecretStorage & { store: Map<string, string> } {
  const store = new Map<string, string>();
  return {
    store,
    async get(key) {
      return store.get(key) ?? null;
    },
    async set(key, value) {
      store.set(key, value);
    },
    async delete(key) {
      store.delete(key);
    },
    async clearAll() {
      store.clear();
    },
  };
}

describe('PKCE and URL helpers', () => {
  it('resolves cloud origin with default fallback and trailing-slash trimming', () => {
    expect(resolveCloudOrigin()).toBe('https://unstuck.sh');
    expect(resolveCloudOrigin('')).toBe('https://unstuck.sh');
    expect(resolveCloudOrigin('   ')).toBe('https://unstuck.sh');
    expect(resolveCloudOrigin('http://localhost:8787/')).toBe('http://localhost:8787');
    expect(resolveCloudOrigin(' https://staging.unstuck.sh/// ')).toBe('https://staging.unstuck.sh');
  });

  it('computes PKCE S256 challenge as b64url(SHA-256(verifier))', async () => {
    // RFC 7636 Appendix B test vector
    const verifier = 'dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk';
    const challenge = await computePkceChallenge(verifier);
    expect(challenge).toBe('E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM');
  });

  it('creates a PKCE session pointing to unstuck.sh/desktop/login', async () => {
    const session = await createPkceSession('Work MacBook');
    const url = new URL(session.loginUrl);
    expect(url.origin).toBe(CLOUD_ORIGIN);
    expect(url.pathname).toBe('/desktop/login');
    expect(url.searchParams.get('state')).toBe(session.state);
    expect(url.searchParams.get('challenge')).toBe(session.challenge);
    expect(url.searchParams.get('name')).toBe('Work MacBook');
    expect(await computePkceChallenge(session.verifier)).toBe(session.challenge);
  });

  it('parses valid deep link callbacks and rejects malformed ones', () => {
    expect(parseAuthCallback('unstuck://auth/callback?code=abc123&state=xyz')).toEqual({
      code: 'abc123',
      state: 'xyz',
    });
    expect(() => parseAuthCallback('https://evil.example/callback?code=1&state=2')).toThrow(/invalid callback/i);
    expect(() => parseAuthCallback('unstuck://auth/callback?code=only')).toThrow(/missing code or state/i);
  });

  it('normalizes relay HTTP and WebSocket URLs', () => {
    expect(relayHttpOrigin('wss://relay.example.com/ws')).toBe('https://relay.example.com');
    expect(relayHttpOrigin('ws://localhost:8787')).toBe('http://localhost:8787');
    expect(relayHttpOrigin('https://relay.example.com/custom')).toBe('https://relay.example.com');
    expect(relayWsUrl('https://relay.example.com')).toBe('wss://relay.example.com');
    expect(relayWsUrl('http://localhost:8787/path')).toBe('ws://localhost:8787/path');
    expect(relayWsUrl('wss://relay.example.com')).toBe('wss://relay.example.com');
  });

  it('encodes raw bytes as unpadded base64url', () => {
    expect(b64urlEncode(new Uint8Array([0xfb, 0xff, 0xfe]))).toBe('-__-');
  });

  it('generates a P-256 ECDH device key pair whose privateKeyJwk imports for deriveBits', async () => {
    const { publicKey, privateKeyJwk } = await generateDeviceKeyPair();
    expect(typeof publicKey).toBe('string');
    expect(publicKey.length).toBeGreaterThan(0);
    expect(privateKeyJwk.kty).toBe('EC');
    expect(privateKeyJwk.crv).toBe('P-256');
    expect(privateKeyJwk.d).toBeTruthy();

    const imported = await crypto.subtle.importKey(
      'jwk',
      privateKeyJwk,
      { name: 'ECDH', namedCurve: 'P-256' },
      false,
      ['deriveBits'],
    );
    expect(imported.type).toBe('private');
    expect(imported.algorithm.name).toBe('ECDH');
    expect(imported.usages).toContain('deriveBits');
  });
});

describe('exchangeCloudAuth', () => {
  it('rejects state mismatch on callback and makes NO token request', async () => {
    const secrets = createMemorySecrets();
    const fetchFn = vi.fn();
    const pending = await createPkceSession('Laptop');

    await expect(
      exchangeCloudAuth({
        pending,
        callbackUrl: 'unstuck://auth/callback?code=good_code&state=wrong_state',
        secrets,
        fetchFn: fetchFn as unknown as typeof fetch,
      }),
    ).rejects.toBeInstanceOf(AuthStateMismatchError);

    expect(fetchFn).not.toHaveBeenCalled();
    expect(secrets.store.size).toBe(0);
  });

  it('stores desktopToken, userSessionToken, and private JWK in keychain and never sends private key over HTTP', async () => {
    const secrets = createMemorySecrets();
    let capturedBody = '';
    const fetchFn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      expect(String(input)).toBe(`${CLOUD_ORIGIN}/api/v1/desktop/token`);
      expect(init?.method).toBe('POST');
      capturedBody = String(init?.body ?? '');
      return new Response(
        JSON.stringify({
          desktopId: 'desk_1',
          token: 'usdt_desktop_tok',
          userSessionToken: 'uss_user_tok',
          relayUrl: 'wss://relay.unstuck.sh',
        }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      );
    });

    const pending = await createPkceSession('Studio Mac');
    const result = await exchangeCloudAuth({
      pending,
      callbackUrl: `unstuck://auth/callback?code=code_999&state=${encodeURIComponent(pending.state)}`,
      computerName: 'Studio Mac',
      platform: 'darwin',
      secrets,
      fetchFn: fetchFn as unknown as typeof fetch,
    });

    expect(result.mode).toBe('cloud');
    expect(result.desktopToken).toBe('usdt_desktop_tok');
    expect(result.userSessionToken).toBe('uss_user_tok');
    expect(result.relayUrl).toBe('wss://relay.unstuck.sh');
    expect(result.privateKeyJwk.d).toBeTruthy();

    // Keychain received all 5 entries
    expect(secrets.store.get('desktop-token')).toBe('usdt_desktop_tok');
    expect(secrets.store.get('user-session-token')).toBe('uss_user_tok');
    expect(secrets.store.get('relay-url')).toBe('wss://relay.unstuck.sh');
    expect(secrets.store.get('mode')).toBe('cloud');
    const storedJwk = JSON.parse(secrets.store.get('private-key-jwk') ?? '{}') as JsonWebKey;
    expect(storedJwk.kty).toBe('EC');
    expect(storedJwk.crv).toBe('P-256');
    expect(storedJwk.d).toBe(result.privateKeyJwk.d);

    // Private key material NEVER sent over HTTP
    const sent = JSON.parse(capturedBody) as Record<string, unknown>;
    expect(sent.code).toBe('code_999');
    expect(sent.verifier).toBe(pending.verifier);
    expect(typeof sent.publicKey).toBe('string');
    expect(capturedBody).not.toContain(String(result.privateKeyJwk.d));
    expect(sent.privateKeyJwk).toBeUndefined();
  });

  it('supports short code fallback and surfaces server errors', async () => {
    const secrets = createMemorySecrets();
    const fetchFn = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      const parsed = JSON.parse(String(init?.body)) as Record<string, unknown>;
      if (parsed.shortCode === 'BAD-CODE') {
        return new Response(JSON.stringify({ error: 'invalid_code' }), { status: 400 });
      }
      expect(parsed.shortCode).toBe('ABCD-EFGH');
      expect(parsed.code).toBeUndefined();
      return new Response(
        JSON.stringify({
          desktopId: 'desk_2',
          token: 'usdt_2',
          userSessionToken: 'uss_2',
          relayUrl: 'wss://relay.unstuck.sh',
        }),
        { status: 200 },
      );
    });

    const pending = await createPkceSession('Laptop');
    await expect(
      exchangeCloudAuth({
        pending,
        shortCode: 'BAD-CODE',
        secrets,
        fetchFn: fetchFn as unknown as typeof fetch,
      }),
    ).rejects.toThrow(/invalid_code/);

    const ok = await exchangeCloudAuth({
      pending,
      shortCode: 'ABCD-EFGH',
      secrets,
      fetchFn: fetchFn as unknown as typeof fetch,
    });
    expect(ok.desktopToken).toBe('usdt_2');
  });
});

describe('pairSelfHostedRelay & session storage', () => {
  it('posts to <relay https origin>/v1/desktop/pair, sets self-hosted mode, and omits userSessionToken', async () => {
    const secrets = createMemorySecrets();
    secrets.store.set('user-session-token', 'stale_cloud_token');

    let capturedBody = '';
    const fetchFn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      expect(String(input)).toBe('https://relay.acme.internal/v1/desktop/pair');
      capturedBody = String(init?.body ?? '');
      return new Response(JSON.stringify({ desktopId: 'self_1', token: 'usdt_self_1' }), { status: 200 });
    });

    const session = await pairSelfHostedRelay({
      relayUrl: 'wss://relay.acme.internal',
      code: 'PAIR-1234',
      computerName: 'Acme Workstation',
      secrets,
      fetchFn: fetchFn as unknown as typeof fetch,
    });

    expect(session.mode).toBe('self-hosted');
    expect(session.userSessionToken).toBeNull();
    expect(session.relayUrl).toBe('wss://relay.acme.internal');
    expect(secrets.store.get('mode')).toBe('self-hosted');
    expect(secrets.store.get('user-session-token')).toBeUndefined();
    expect(capturedBody).not.toContain(String(session.privateKeyJwk.d));

    const loaded = await loadStoredSession(secrets);
    expect(loaded).toMatchObject({
      mode: 'self-hosted',
      desktopToken: 'usdt_self_1',
      userSessionToken: null,
      relayUrl: 'wss://relay.acme.internal',
    });

    await clearStoredSession(secrets);
    expect(await loadStoredSession(secrets)).toBeNull();

    // Corrupt JWK returns null cleanly
    secrets.store.set('desktop-token', 'tok');
    secrets.store.set('relay-url', 'wss://r.test');
    secrets.store.set('private-key-jwk', '{bad-json');
    expect(await loadStoredSession(secrets)).toBeNull();
  });

  it('rejects missing credentials, invalid URLs, and server errors during pairing', async () => {
    const secrets = createMemorySecrets();
    const pending = await createPkceSession('Laptop');

    expect(() => parseAuthCallback('not a url')).toThrow(/invalid callback/i);
    await expect(exchangeCloudAuth({ pending, secrets })).rejects.toThrow(/required/i);

    const failFetch = vi.fn(async () => new Response(JSON.stringify({ error: 'invalid_or_expired_code' }), { status: 401 }));
    await expect(
      pairSelfHostedRelay({
        relayUrl: 'https://relay.example.com',
        code: 'BAD',
        secrets,
        fetchFn: failFetch as unknown as typeof fetch,
      }),
    ).rejects.toThrow(/invalid_or_expired_code/);
  });

  it('wraps Tauri secret commands cleanly', async () => {
    const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'secrets_get') return `val:${String(args?.key)}`;
      return undefined;
    });
    const storage = createTauriSecretStorage(async <T = unknown>(cmd: string, args?: Record<string, unknown>) => {
      return (args === undefined ? await invoke(cmd) : await invoke(cmd, args)) as T;
    });
    expect(await storage.get('mode')).toBe('val:mode');
    await storage.set('mode', 'cloud');
    await storage.delete('user-session-token');
    await storage.clearAll();
    expect(invoke).toHaveBeenCalledWith('secrets_set', { key: 'mode', value: 'cloud' });
    expect(invoke).toHaveBeenCalledWith('secrets_delete', { key: 'user-session-token' });
    expect(invoke).toHaveBeenCalledWith('secrets_clear_all');
  });
});
