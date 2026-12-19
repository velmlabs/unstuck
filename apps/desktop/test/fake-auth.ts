import { vi } from 'vitest';
import type { NativeAuth, StoredAuthSession } from '../src/auth';

export type FakeAuth = NativeAuth & {
  session: StoredAuthSession | null;
  status: ReturnType<typeof vi.fn>;
  cloudSignIn: ReturnType<typeof vi.fn>;
  pairSelfHosted: ReturnType<typeof vi.fn>;
  signOut: ReturnType<typeof vi.fn>;
};

/** In-memory stand-in for the Rust auth commands. */
export function createFakeAuth(initial: StoredAuthSession | null = null): FakeAuth {
  const fake = {
    session: initial,
  } as FakeAuth;
  fake.status = vi.fn(async () => fake.session);
  fake.cloudSignIn = vi.fn(async () => {
    fake.session = { mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'desk_1' };
    return fake.session;
  });
  fake.pairSelfHosted = vi.fn(async (req: { relayUrl: string }) => {
    fake.session = { mode: 'self-hosted', relayUrl: req.relayUrl };
    return fake.session;
  });
  fake.signOut = vi.fn(async () => {
    fake.session = null;
  });
  return fake;
}

export const CLOUD_SESSION: StoredAuthSession = { mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'desk_1' };
export const SELF_HOSTED_SESSION: StoredAuthSession = { mode: 'self-hosted', relayUrl: 'wss://relay.self.test' };
