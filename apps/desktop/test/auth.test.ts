import { describe, expect, it, vi } from 'vitest';
import {
  AuthStateMismatchError,
  CLOUD_ORIGIN,
  b64urlEncode,
  computePkceChallenge,
  createPkceSession,
  createTauriAuth,
  exchangeCloudAuth,
  parseAuthCallback,
  resolveCloudOrigin,
  type NativeAuth,
} from '../src/auth';

function createFakeNative(): NativeAuth & { cloudSignIn: ReturnType<typeof vi.fn> } {
  return {
    status: vi.fn(async () => null),
    cloudSignIn: vi.fn(async () => ({ mode: 'cloud' as const, relayUrl: 'wss://relay.unstuck.sh', desktopId: 'desk_1' })),
    pairSelfHosted: vi.fn(),
    signOut: vi.fn(),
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

  it('encodes raw bytes as unpadded base64url', () => {
    expect(b64urlEncode(new Uint8Array([0xfb, 0xff, 0xfe]))).toBe('-__-');
  });
});

describe('exchangeCloudAuth', () => {
  it('rejects state mismatch on callback and never calls Rust', async () => {
    const native = createFakeNative();
    const pending = await createPkceSession('Laptop');

    await expect(
      exchangeCloudAuth({
        pending,
        callbackUrl: 'unstuck://auth/callback?code=good_code&state=wrong_state',
        native,
      }),
    ).rejects.toBeInstanceOf(AuthStateMismatchError);
    expect(native.cloudSignIn).not.toHaveBeenCalled();
  });

  it('passes the callback code and the pending verifier to Rust and returns no secrets', async () => {
    const native = createFakeNative();
    const pending = await createPkceSession('Studio Mac');
    const result = await exchangeCloudAuth({
      pending,
      callbackUrl: `unstuck://auth/callback?code=code_999&state=${encodeURIComponent(pending.state)}`,
      computerName: ' Studio Mac ',
      platform: 'darwin',
      native,
    });

    expect(native.cloudSignIn).toHaveBeenCalledWith({
      verifier: pending.verifier,
      code: 'code_999',
      name: 'Studio Mac',
      platform: 'darwin',
    });
    expect(result).toEqual({ mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'desk_1' });
  });

  it('sends a short code with the pending verifier, and requires a code', async () => {
    const native = createFakeNative();
    const pending = await createPkceSession('Laptop');
    await exchangeCloudAuth({ pending, shortCode: ' ABCD-EFGH ', native });
    expect(native.cloudSignIn).toHaveBeenCalledWith({ verifier: pending.verifier, shortCode: 'ABCD-EFGH' });
    await expect(exchangeCloudAuth({ pending, native })).rejects.toThrow(/required/i);
    expect(() => parseAuthCallback('not a url')).toThrow(/invalid callback/i);
  });
});

describe('createTauriAuth', () => {
  it('maps to the Rust auth commands', async () => {
    const invoke = vi.fn(async (cmd: string, _args?: Record<string, unknown>) => {
      if (cmd === 'auth_status') return { mode: 'cloud', relayUrl: 'wss://r' };
      if (cmd === 'auth_cloud_sign_in') return { mode: 'cloud', relayUrl: 'wss://r' };
      if (cmd === 'auth_pair_self_hosted') return { mode: 'self-hosted', relayUrl: 'ws://r' };
      return undefined;
    });
    const auth = createTauriAuth(invoke as never);
    expect(await auth.status()).toEqual({ mode: 'cloud', relayUrl: 'wss://r' });
    await auth.cloudSignIn({ verifier: 'v', code: 'c' });
    await auth.pairSelfHosted({ relayUrl: 'ws://r', code: 'P', name: 'Box' });
    await auth.signOut(true);
    expect(invoke).toHaveBeenCalledWith('auth_cloud_sign_in', { request: { verifier: 'v', code: 'c' } });
    expect(invoke).toHaveBeenCalledWith('auth_pair_self_hosted', { request: { relayUrl: 'ws://r', code: 'P', name: 'Box' } });
    expect(invoke).toHaveBeenCalledWith('auth_sign_out', { remote: true });
  });

  it('turns Rust string errors into Error objects', async () => {
    const failing = createTauriAuth((async () => {
      throw 'invalid_code';
    }) as never);
    await expect(failing.cloudSignIn({ verifier: 'v', shortCode: 'X' })).rejects.toThrow('invalid_code');
    await expect(failing.pairSelfHosted({ relayUrl: 'ws://r', code: 'X' })).rejects.toThrow('invalid_code');

    const empty = createTauriAuth((async () => {
      throw undefined;
    }) as never);
    await expect(empty.cloudSignIn({ verifier: 'v', shortCode: 'X' })).rejects.toThrow('Sign-in failed');
    await expect(empty.pairSelfHosted({ relayUrl: 'ws://r', code: 'X' })).rejects.toThrow('Relay pairing failed');

    const err = new Error('boom');
    const throwsError = createTauriAuth((async () => {
      throw err;
    }) as never);
    await expect(throwsError.cloudSignIn({ verifier: 'v', shortCode: 'X' })).rejects.toBe(err);
  });
});
