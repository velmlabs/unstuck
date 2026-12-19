// Cloud PKCE sign-in and self-hosted relay pairing. The PKCE verifier is made here (it is
// single-use and bound to the challenge); the token exchange, the P-256 device key and
// every stored secret live in Rust (src-tauri/src/auth.rs). The webview only learns the
// mode, relay URL and desktop id.
export function resolveCloudOrigin(override?: string): string {
  const trimmed = override?.trim();
  return (trimmed && trimmed.length > 0 ? trimmed : 'https://unstuck.sh').replace(/\/+$/, '');
}

export const CLOUD_ORIGIN = resolveCloudOrigin(
  (import.meta as { env?: { VITE_CLOUD_ORIGIN?: string } }).env?.VITE_CLOUD_ORIGIN,
);

export type AuthMode = 'cloud' | 'self-hosted';

export interface PkceSession {
  verifier: string;
  challenge: string;
  state: string;
  loginUrl: string;
}

/** What the webview knows about the stored session: no tokens, no keys. */
export interface StoredAuthSession {
  mode: AuthMode;
  relayUrl: string;
  desktopId?: string;
}

export interface CloudSignInRequest {
  verifier: string;
  code?: string;
  shortCode?: string;
  name?: string;
  platform?: string;
}

export interface SelfHostedPairRequest {
  relayUrl: string;
  code: string;
  name?: string;
}

export interface NativeAuth {
  status(): Promise<StoredAuthSession | null>;
  cloudSignIn(request: CloudSignInRequest): Promise<StoredAuthSession>;
  pairSelfHosted(request: SelfHostedPairRequest): Promise<StoredAuthSession>;
  /** `remote` also removes this desktop from Cloud (not done when the session was revoked). */
  signOut(remote: boolean): Promise<void>;
}

export class AuthStateMismatchError extends Error {
  constructor() {
    super('Sign-in state mismatch. Please try signing in again.');
    this.name = 'AuthStateMismatchError';
  }
}

type Invoke = <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

function toError(err: unknown, fallback: string): Error {
  if (err instanceof Error) return err;
  return new Error(typeof err === 'string' && err ? err : fallback);
}

export function createTauriAuth(invoke: Invoke): NativeAuth {
  return {
    status: () => invoke<StoredAuthSession | null>('auth_status'),
    cloudSignIn: (request) =>
      invoke<StoredAuthSession>('auth_cloud_sign_in', { request }).catch((err: unknown) => {
        throw toError(err, 'Sign-in failed');
      }),
    pairSelfHosted: (request) =>
      invoke<StoredAuthSession>('auth_pair_self_hosted', { request }).catch((err: unknown) => {
        throw toError(err, 'Relay pairing failed');
      }),
    signOut: async (remote) => {
      await invoke('auth_sign_out', { remote });
    },
  };
}

export function b64urlEncode(bytes: Uint8Array): string {
  let bin = '';
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

export function randomUrlSafe(byteLength = 32): string {
  const bytes = new Uint8Array(byteLength);
  crypto.getRandomValues(bytes);
  return b64urlEncode(bytes);
}

export async function computePkceChallenge(verifier: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
  return b64urlEncode(new Uint8Array(digest));
}

export async function createPkceSession(computerName: string, cloudOrigin = CLOUD_ORIGIN): Promise<PkceSession> {
  const verifier = randomUrlSafe(32);
  const challenge = await computePkceChallenge(verifier);
  const state = randomUrlSafe(24);
  const params = new URLSearchParams({
    state,
    challenge,
    name: computerName.trim() || 'Your computer',
  });
  return {
    verifier,
    challenge,
    state,
    loginUrl: `${cloudOrigin.replace(/\/$/, '')}/desktop/login?${params.toString()}`,
  };
}

export function parseAuthCallback(callbackUrl: string): { code: string; state: string } {
  let parsed: URL;
  try {
    parsed = new URL(callbackUrl);
  } catch {
    throw new Error('Invalid callback URL');
  }
  if (parsed.protocol !== 'unstuck:' || parsed.hostname !== 'auth' || parsed.pathname !== '/callback') {
    throw new Error('Invalid callback URL');
  }
  const code = parsed.searchParams.get('code') ?? '';
  const state = parsed.searchParams.get('state') ?? '';
  if (!code || !state) {
    throw new Error('Callback URL is missing code or state');
  }
  return { code, state };
}

export async function exchangeCloudAuth(params: {
  pending: PkceSession;
  callbackUrl?: string;
  shortCode?: string;
  computerName?: string;
  platform?: string;
  native: NativeAuth;
}): Promise<StoredAuthSession> {
  const request: CloudSignInRequest = { verifier: params.pending.verifier };
  if (params.callbackUrl) {
    const parsed = parseAuthCallback(params.callbackUrl);
    if (parsed.state !== params.pending.state) {
      throw new AuthStateMismatchError();
    }
    request.code = parsed.code;
  } else if (params.shortCode?.trim()) {
    request.shortCode = params.shortCode.trim();
  } else {
    throw new Error('Either callbackUrl or shortCode is required');
  }
  if (params.computerName?.trim()) request.name = params.computerName.trim();
  if (params.platform?.trim()) request.platform = params.platform.trim();
  return params.native.cloudSignIn(request);
}
