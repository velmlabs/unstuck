// Cloud PKCE sign-in, self-hosted relay pairing, P-256 key generation, and keychain storage.
export function resolveCloudOrigin(override?: string): string {
  const trimmed = override?.trim();
  return (trimmed && trimmed.length > 0 ? trimmed : 'https://unstuck.sh').replace(/\/+$/, '');
}

export const CLOUD_ORIGIN = resolveCloudOrigin(
  (import.meta as { env?: { VITE_CLOUD_ORIGIN?: string } }).env?.VITE_CLOUD_ORIGIN,
);

export const SECRET_KEY_DESKTOP_TOKEN = 'desktop-token';
export const SECRET_KEY_USER_SESSION_TOKEN = 'user-session-token';
export const SECRET_KEY_PRIVATE_KEY_JWK = 'private-key-jwk';
export const SECRET_KEY_RELAY_URL = 'relay-url';
export const SECRET_KEY_MODE = 'mode';

export type AuthMode = 'cloud' | 'self-hosted';

export interface SecretStorage {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
  delete(key: string): Promise<void>;
  clearAll(): Promise<void>;
}

export interface PkceSession {
  verifier: string;
  challenge: string;
  state: string;
  loginUrl: string;
}

export interface DeviceKeyPair {
  publicKey: string;
  privateKeyJwk: JsonWebKey;
}

export interface StoredAuthSession {
  mode: AuthMode;
  desktopId?: string;
  desktopToken: string;
  userSessionToken: string | null;
  relayUrl: string;
  privateKeyJwk: JsonWebKey;
}

export class AuthStateMismatchError extends Error {
  constructor() {
    super('Sign-in state mismatch. Please try signing in again.');
    this.name = 'AuthStateMismatchError';
  }
}

export function createTauriSecretStorage(
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>,
): SecretStorage {
  return {
    get: (key) => invoke<string | null>('secrets_get', { key }),
    set: async (key, value) => {
      await invoke('secrets_set', { key, value });
    },
    delete: async (key) => {
      await invoke('secrets_delete', { key });
    },
    clearAll: async () => {
      await invoke('secrets_clear_all');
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

export async function generateDeviceKeyPair(): Promise<DeviceKeyPair> {
  const pair = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
  const rawPublic = new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey));
  const privateKeyJwk = await crypto.subtle.exportKey('jwk', pair.privateKey);
  return {
    publicKey: b64urlEncode(rawPublic),
    privateKeyJwk,
  };
}

export function relayHttpOrigin(relayUrl: string): string {
  const u = new URL(relayUrl.trim());
  const protocol = u.protocol === 'wss:' ? 'https:' : u.protocol === 'ws:' ? 'http:' : u.protocol;
  return `${protocol}//${u.host}`;
}

export function relayWsUrl(relayUrl: string): string {
  const u = new URL(relayUrl.trim());
  const protocol = u.protocol === 'https:' ? 'wss:' : u.protocol === 'http:' ? 'ws:' : u.protocol;
  const path = u.pathname === '/' ? '' : u.pathname;
  return `${protocol}//${u.host}${path}${u.search}`;
}

export async function exchangeCloudAuth(params: {
  pending: PkceSession;
  callbackUrl?: string;
  shortCode?: string;
  computerName?: string;
  platform?: string;
  cloudOrigin?: string;
  fetchFn?: typeof fetch;
  secrets: SecretStorage;
  generateKeyPair?: typeof generateDeviceKeyPair;
}): Promise<StoredAuthSession> {
  let code: string | undefined;
  let shortCode: string | undefined;

  if (params.callbackUrl) {
    const parsed = parseAuthCallback(params.callbackUrl);
    if (parsed.state !== params.pending.state) {
      throw new AuthStateMismatchError();
    }
    code = parsed.code;
  } else if (params.shortCode?.trim()) {
    shortCode = params.shortCode.trim();
  } else {
    throw new Error('Either callbackUrl or shortCode is required');
  }

  const keyPair = await (params.generateKeyPair ?? generateDeviceKeyPair)();
  const fetchFn = params.fetchFn ?? fetch;
  const origin = (params.cloudOrigin ?? CLOUD_ORIGIN).replace(/\/$/, '');

  const payload: Record<string, unknown> = {
    verifier: params.pending.verifier,
    publicKey: keyPair.publicKey,
  };
  if (code) payload.code = code;
  if (shortCode) payload.shortCode = shortCode;
  if (params.computerName?.trim()) payload.name = params.computerName.trim();
  if (params.platform?.trim()) payload.platform = params.platform.trim();

  const res = await fetchFn(`${origin}/api/v1/desktop/token`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = (await res.json().catch(() => ({}))) as {
    desktopId?: string;
    token?: string;
    userSessionToken?: string;
    relayUrl?: string;
    error?: string;
  };
  if (!res.ok || !body.token || !body.userSessionToken || !body.relayUrl) {
    throw new Error(body.error ?? `Sign-in failed (${res.status})`);
  }

  await params.secrets.set(SECRET_KEY_DESKTOP_TOKEN, body.token);
  await params.secrets.set(SECRET_KEY_USER_SESSION_TOKEN, body.userSessionToken);
  await params.secrets.set(SECRET_KEY_PRIVATE_KEY_JWK, JSON.stringify(keyPair.privateKeyJwk));
  await params.secrets.set(SECRET_KEY_RELAY_URL, body.relayUrl);
  await params.secrets.set(SECRET_KEY_MODE, 'cloud');

  return {
    mode: 'cloud',
    desktopId: body.desktopId,
    desktopToken: body.token,
    userSessionToken: body.userSessionToken,
    relayUrl: body.relayUrl,
    privateKeyJwk: keyPair.privateKeyJwk,
  };
}

export async function pairSelfHostedRelay(params: {
  relayUrl: string;
  code: string;
  computerName?: string;
  fetchFn?: typeof fetch;
  secrets: SecretStorage;
  generateKeyPair?: typeof generateDeviceKeyPair;
}): Promise<StoredAuthSession> {
  const keyPair = await (params.generateKeyPair ?? generateDeviceKeyPair)();
  const fetchFn = params.fetchFn ?? fetch;
  const httpOrigin = relayHttpOrigin(params.relayUrl);
  const wsUrl = relayWsUrl(params.relayUrl);

  const payload: Record<string, unknown> = {
    code: params.code.trim(),
    publicKey: keyPair.publicKey,
  };
  if (params.computerName?.trim()) payload.name = params.computerName.trim();

  const res = await fetchFn(`${httpOrigin}/v1/desktop/pair`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = (await res.json().catch(() => ({}))) as {
    desktopId?: string;
    token?: string;
    error?: string;
  };
  if (!res.ok || !body.token) {
    throw new Error(body.error ?? `Relay pairing failed (${res.status})`);
  }

  await params.secrets.set(SECRET_KEY_DESKTOP_TOKEN, body.token);
  await params.secrets.set(SECRET_KEY_PRIVATE_KEY_JWK, JSON.stringify(keyPair.privateKeyJwk));
  await params.secrets.set(SECRET_KEY_RELAY_URL, wsUrl);
  await params.secrets.set(SECRET_KEY_MODE, 'self-hosted');
  await params.secrets.delete(SECRET_KEY_USER_SESSION_TOKEN);

  return {
    mode: 'self-hosted',
    desktopId: body.desktopId,
    desktopToken: body.token,
    userSessionToken: null,
    relayUrl: wsUrl,
    privateKeyJwk: keyPair.privateKeyJwk,
  };
}

export async function loadStoredSession(secrets: SecretStorage): Promise<StoredAuthSession | null> {
  const [desktopToken, relayUrl, rawJwk, rawMode, userSessionToken] = await Promise.all([
    secrets.get(SECRET_KEY_DESKTOP_TOKEN),
    secrets.get(SECRET_KEY_RELAY_URL),
    secrets.get(SECRET_KEY_PRIVATE_KEY_JWK),
    secrets.get(SECRET_KEY_MODE),
    secrets.get(SECRET_KEY_USER_SESSION_TOKEN),
  ]);
  if (!desktopToken || !relayUrl || !rawJwk) return null;
  let privateKeyJwk: JsonWebKey;
  try {
    privateKeyJwk = JSON.parse(rawJwk) as JsonWebKey;
  } catch {
    return null;
  }
  const mode: AuthMode = rawMode === 'cloud' ? 'cloud' : 'self-hosted';
  return {
    mode,
    desktopToken,
    userSessionToken: mode === 'cloud' ? userSessionToken : null,
    relayUrl,
    privateKeyJwk,
  };
}

export async function clearStoredSession(secrets: SecretStorage): Promise<void> {
  await secrets.clearAll();
}
