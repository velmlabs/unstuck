import type { RelayEvent } from '@velmlabs/unstuck-relay-core';
import { createRelayWorker } from '../../src/worker';

/** Test-only hooks: the events the relay reports, a controllable clock, and an override for authorize. */
export const probe = {
  events: [] as RelayEvent[],
  offset: 0,
  refuse: null as null | 402,
};

const relay = createRelayWorker({
  now: () => Date.now() + probe.offset,
  // Some hosts' hooks are async (e.g. writing usage to D1): exercise both shapes.
  onEvent: (e) => (probe.events.push(e), e.name === 'session_closed' || e.name === 'desktop_session_closed' ? Promise.resolve() : undefined),
  authorize: async (key, _ctx, env) => {
    if (probe.refuse) return { ok: false, status: probe.refuse, error: 'quota' };
    const keys = (env.AGENT_KEYS ?? '').split(',');
    return key && keys.includes(key) ? { ok: true, account: `acct:${key}` } : { ok: false, status: 401, error: 'unauthorized' };
  },
  desktops: {
    host: async (token) => {
      if (token === 'throw') throw new Error('boom');
      if (token === 'bad') return { ok: false, status: 401 };
      if (token === 'forbidden') return { ok: false, status: 403 };
      return { ok: true, desktopId: token, account: `acct:${token}` };
    },
    agent: async (secret, desktopId) => {
      if (secret === 'throw') throw new Error('boom');
      if (secret === 'bad') return { ok: false, status: 401, error: 'unauthorized' };
      if (secret === 'quota') return { ok: false, status: 402, error: 'relay_quota_exceeded' };
      return {
        ok: true,
        sessionId: secret,
        account: `acct:${desktopId}`,
        keyName: 'CI Agent',
        keyHint: 'uk_1234',
        keyId: 'kid_ci_agent',
        agentPublicKey: 'pk_test',
        credential: 'cred_test',
        profile: 'Default',
        ...(secret.startsWith('keyed-') ? { keyed: true, purpose: 'browser' as const } : {}),
      };
    },
  },
});

export default { fetch: relay.fetch };
export const RelaySessionDO = relay.RelaySessionDO;
export const DesktopHubDO = relay.DesktopHubDO;
