import { describe, it, expect, beforeEach } from 'vitest';
import { env, exports } from 'cloudflare:workers';
import { evictDurableObject, runDurableObjectAlarm, runInDurableObject } from 'cloudflare:test';
import {
  DESKTOP_LIMITS,
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_TOKEN_PREFIX,
} from '@velmlabs/unstuck-protocol';
import type { DesktopAgentGrant, DesktopAuthorizer, DesktopHubRecord } from '@velmlabs/unstuck-relay-core';
import { closeDesktopHub, createRelayWorker } from '../src/worker';
import { probe } from './fixtures/worker';
import { FetchWs, waitFor } from './helpers';

const BASE = 'https://relay.test';
const desktopStub = (desktopId: string) => env.DESKTOP_HUB!.get(env.DESKTOP_HUB!.idFromName(desktopId));

async function toBytes(d: unknown): Promise<Uint8Array> {
  if (d instanceof Uint8Array) return d;
  if (typeof Blob !== 'undefined' && d instanceof Blob) return new Uint8Array(await d.arrayBuffer());
  return new Uint8Array(d as ArrayBuffer);
}

async function openDesktopWs(path: string, protocols: string[]) {
  const ws = new FetchWs(`wss://relay.test${path}`, protocols);
  const texts: string[] = [];
  const binaries: Uint8Array[] = [];
  let closeInfo: { code: number; reason: string } | null = null;
  ws.onmessage = (e) => {
    if (typeof e.data === 'string') texts.push(e.data);
    else void toBytes(e.data).then((b) => binaries.push(b));
  };
  ws.onclose = (e) => {
    closeInfo = { code: e.code, reason: e.reason };
  };
  await waitFor(() => ws.readyState === 1 || closeInfo !== null);
  return { ws, texts, binaries, closeInfo: () => closeInfo };
}

async function waitForAsync(cond: () => Promise<boolean>, ms = 5000) {
  const end = Date.now() + ms;
  while (!(await cond())) {
    if (Date.now() > end) throw new Error('timed out waiting');
    await new Promise((r) => setTimeout(r, 10));
  }
}

async function closeCodeOf(res: Response): Promise<{ code: number; reason: string }> {
  const ws = res.webSocket!;
  ws.accept();
  return new Promise((resolve) => ws.addEventListener('close', (e) => resolve({ code: e.code, reason: e.reason })));
}

beforeEach(() => {
  probe.events = [];
  probe.offset = 0;
  probe.refuse = null;
  FetchWs.all = [];
});

describe('desktop routes disabled without desktops authorizer', () => {
  it('returns 404 for host and agent routes when desktops option is omitted', async () => {
    const relay = createRelayWorker();
    const hostRes = await relay.fetch(
      new Request(`${BASE}/v1/desktop/host`, {
        headers: {
          Upgrade: 'websocket',
          'Sec-WebSocket-Protocol': `${DESKTOP_SUBPROTOCOL}, ${DESKTOP_TOKEN_PREFIX}tok-1`,
        },
      }),
      env,
    );
    expect(hostRes.status).toBe(404);

    const agentRes = await relay.fetch(
      new Request(`${BASE}/v1/desktop/desk-1/agent`, {
        headers: {
          Upgrade: 'websocket',
          'Sec-WebSocket-Protocol': `${DESKTOP_SUBPROTOCOL}, ${DESKTOP_SECRET_PREFIX}sec-1`,
        },
      }),
      env,
    );
    expect(agentRes.status).toBe(404);
  });

  it('returns 404 when DESKTOP_HUB binding is absent even if desktops authorizer is configured', async () => {
    const auth: DesktopAuthorizer = {
      host: async () => ({ ok: true, desktopId: 'desk-1', account: 'acct-1' }),
      agent: async () => ({ ok: false, status: 401, error: 'unauthorized' }),
    };
    const relay = createRelayWorker({ desktops: auth });
    const res = await relay.fetch(
      new Request(`${BASE}/v1/desktop/host`, {
        headers: {
          Upgrade: 'websocket',
          'Sec-WebSocket-Protocol': `${DESKTOP_SUBPROTOCOL}, ${DESKTOP_TOKEN_PREFIX}tok-1`,
        },
      }),
      { ...env, DESKTOP_HUB: undefined },
    );
    expect(res.status).toBe(404);
  });
});

describe('desktop route validation and auth refusals', () => {
  it('returns 426 for non-upgrade requests on host and agent routes', async () => {
    const hostRes = await exports.default.fetch(new Request(`${BASE}/v1/desktop/host`));
    expect(hostRes.status).toBe(426);
    const agentRes = await exports.default.fetch(new Request(`${BASE}/v1/desktop/desk-426/agent`));
    expect(agentRes.status).toBe(426);
  });

  it('refuses bad, missing, forbidden, and throwing host tokens with 4401/4403', async () => {
    const bad = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}bad`]);
    await waitFor(() => bad.closeInfo() !== null);
    expect(bad.ws.protocol).toBe(DESKTOP_SUBPROTOCOL);
    expect(bad.closeInfo()!.code).toBe(4401);

    const missing = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL]);
    await waitFor(() => missing.closeInfo() !== null);
    expect(missing.closeInfo()!.code).toBe(4401);

    const forbidden = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}forbidden`]);
    await waitFor(() => forbidden.closeInfo() !== null);
    expect(forbidden.closeInfo()!.code).toBe(4403);

    const throwing = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}throw`]);
    await waitFor(() => throwing.closeInfo() !== null);
    expect(throwing.closeInfo()!.code).toBe(4403);
  });

  it('refuses bad, missing, quota-exceeded, and throwing agent secrets with 4401/4402/4403', async () => {
    const bad = await openDesktopWs('/v1/desktop/desk-auth/agent', [DESKTOP_SUBPROTOCOL, `${DESKTOP_SECRET_PREFIX}bad`]);
    await waitFor(() => bad.closeInfo() !== null);
    expect(bad.ws.protocol).toBe(DESKTOP_SUBPROTOCOL);
    expect(bad.closeInfo()!.code).toBe(4401);

    const missing = await openDesktopWs('/v1/desktop/desk-auth/agent', [DESKTOP_SUBPROTOCOL]);
    await waitFor(() => missing.closeInfo() !== null);
    expect(missing.closeInfo()!.code).toBe(4401);

    const quota = await openDesktopWs('/v1/desktop/desk-auth/agent', [DESKTOP_SUBPROTOCOL, `${DESKTOP_SECRET_PREFIX}quota`]);
    await waitFor(() => quota.closeInfo() !== null);
    expect(quota.closeInfo()!.code).toBe(4402);

    const throwing = await openDesktopWs('/v1/desktop/desk-auth/agent', [DESKTOP_SUBPROTOCOL, `${DESKTOP_SECRET_PREFIX}throw`]);
    await waitFor(() => throwing.closeInfo() !== null);
    expect(throwing.closeInfo()!.code).toBe(4403);
  });

  it('supports desktops as a factory function (env) => DesktopAuthorizer', async () => {
    const relay = createRelayWorker({
      desktops: () => ({
        host: async () => ({ ok: false, status: 401 }),
        agent: async () => ({ ok: false, status: 401, error: 'bad_secret' }),
      }),
    });
    const res = await relay.fetch(
      new Request(`${BASE}/v1/desktop/host`, {
        headers: {
          Upgrade: 'websocket',
          'Sec-WebSocket-Protocol': `${DESKTOP_SUBPROTOCOL}, ${DESKTOP_TOKEN_PREFIX}any`,
        },
      }),
      env,
    );
    expect(res.status).toBe(101);
    expect((await closeCodeOf(res)).code).toBe(4401);
  });
});

describe('DesktopHubDO end-to-end and hibernation', () => {
  it('connects host and agent, exchanges binary frames both ways, emits events, and cleans up storage on close', async () => {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-e2e`]);
    expect(host.ws.protocol).toBe(DESKTOP_SUBPROTOCOL);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_online' && e.desktopId === 'desk-e2e'));

    const agent = await openDesktopWs('/v1/desktop/desk-e2e/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-e2e`,
    ]);
    expect(agent.ws.protocol).toBe(DESKTOP_SUBPROTOCOL);

    await waitFor(() => host.texts.length > 0);
    const agentMsg = JSON.parse(host.texts[0]!);
    expect(agentMsg).toMatchObject({
      t: 'agent',
      sessionId: 'sess-e2e',
      keyName: 'CI Agent',
      keyHint: 'uk_1234',
      keyId: 'kid_ci_agent',
      profile: 'Default',
    });

    host.ws.send(JSON.stringify({ t: 'accept', sessionId: 'sess-e2e' }));
    await waitFor(() => agent.texts.some((t) => JSON.parse(t).t === 'ready'));
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_session_opened' && e.sessionId === 'sess-e2e'));

    const a2h = new Uint8Array([1, 2, 3, 4, 5]);
    agent.ws.send(a2h);
    await waitFor(() => host.binaries.length === 1);
    expect(Array.from(host.binaries[0]!)).toEqual([1, 2, 3, 4, 5]);

    const h2a = new Uint8Array([9, 8, 7]);
    host.ws.send(h2a);
    await waitFor(() => agent.binaries.length === 1);
    expect(Array.from(agent.binaries[0]!)).toEqual([9, 8, 7]);

    host.ws.close(1000, 'bye');
    await waitFor(() => agent.closeInfo() !== null);
    expect(agent.texts.some((t) => JSON.parse(t).error === 'desktop_offline')).toBe(true);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_offline' && e.desktopId === 'desk-e2e'));

    const left = await runInDurableObject(desktopStub('desk-e2e'), async (_i, state) => ({
      keys: (await state.storage.list()).size,
      alarm: await state.storage.getAlarm(),
    }));
    expect(left).toEqual({ keys: 0, alarm: null });
  });

  it('returns desktop_offline when no host is connected and desktop_busy when another session is active', async () => {
    const offlineAgent = await openDesktopWs('/v1/desktop/desk-none/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-offline`,
    ]);
    await waitFor(() => offlineAgent.closeInfo() !== null);
    expect(offlineAgent.texts.map((t) => JSON.parse(t))).toContainEqual({ t: 'closed', error: 'desktop_offline' });
    expect(offlineAgent.closeInfo()!.code).toBe(1000);

    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-busy`]);
    const agent1 = await openDesktopWs('/v1/desktop/desk-busy/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-busy-1`,
    ]);
    await waitFor(() => host.texts.length === 1);

    const agent2 = await openDesktopWs('/v1/desktop/desk-busy/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-busy-2`,
    ]);
    await waitFor(() => agent2.closeInfo() !== null);
    expect(agent2.texts.map((t) => JSON.parse(t))).toContainEqual({
      t: 'closed',
      error: 'desktop_busy',
    });

    agent1.ws.close();
    host.ws.close();
  });

  it('hibernation: host and active session survive Durable Object eviction via persisted() and rebind()', async () => {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-hib`]);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_online' && e.desktopId === 'desk-hib'));

    // Evict DO while only host is connected (simulates hibernation / restart)
    await evictDurableObject(desktopStub('desk-hib'));
    const recAfterHost = await runInDurableObject(desktopStub('desk-hib'), async (_i, state) =>
      state.storage.get<DesktopHubRecord>('rec'),
    );
    expect(recAfterHost).toMatchObject({ desktopId: 'desk-hib', hostOnline: true, session: null });

    // Agent connects after DO restart: host must still receive the agent frame
    const agent = await openDesktopWs('/v1/desktop/desk-hib/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-hib`,
    ]);
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent'));
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: 'sess-hib' }));
    await waitFor(() => agent.texts.some((t) => JSON.parse(t).t === 'ready'));

    // Evict DO again while session is live, then exchange binary frames both ways
    await evictDurableObject(desktopStub('desk-hib'));
    agent.ws.send(new Uint8Array([42, 43]));
    await waitFor(() => host.binaries.length === 1);
    expect(Array.from(host.binaries[0]!)).toEqual([42, 43]);

    host.ws.send(new Uint8Array([99, 100]));
    await waitFor(() => agent.binaries.length === 1);
    expect(Array.from(agent.binaries[0]!)).toEqual([99, 100]);

    host.ws.close();
    await waitFor(() => agent.closeInfo() !== null);
  });

  it('replaces host and agent sockets cleanly on reconnect and drives heartbeat via alarm()', async () => {
    const host1 = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-reconn`]);
    const host2 = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-reconn`]);
    await waitFor(() => host1.closeInfo() !== null);
    expect(host1.closeInfo()!.code).toBe(4409);

    const agent1 = await openDesktopWs('/v1/desktop/desk-reconn/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-reconn`,
    ]);
    await waitFor(() => host2.texts.some((t) => JSON.parse(t).t === 'agent'));
    host2.ws.send(JSON.stringify({ t: 'accept', sessionId: 'sess-reconn' }));
    await waitFor(() => agent1.texts.some((t) => JSON.parse(t).t === 'ready'));

    // Reconnect agent with the same sessionId
    const agent2 = await openDesktopWs('/v1/desktop/desk-reconn/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-reconn`,
    ]);
    await waitFor(() => agent1.closeInfo() !== null);
    expect(agent1.closeInfo()!.code).toBe(4409);
    await waitFor(() => agent2.texts.some((t) => JSON.parse(t).t === 'ready'));

    // Advance clock past heartbeatMs and run the DO alarm
    probe.offset += DESKTOP_LIMITS.heartbeatMs + 1;
    await runDurableObjectAlarm(desktopStub('desk-reconn'));
    await waitFor(() => host2.texts.some((t) => JSON.parse(t).t === 'ping'));

    // Alarm on an empty DO is harmless
    host2.ws.close();
    await waitFor(() => agent2.closeInfo() !== null);
    await runDurableObjectAlarm(desktopStub('desk-empty-alarm'));

    // webSocketError on an open socket behaves like close
    const host3 = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-err`]);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_online' && e.desktopId === 'desk-err'));
    await runInDurableObject(desktopStub('desk-err'), async (inst, state) => {
      const ws = state.getWebSockets()[0]!;
      await (inst as unknown as { webSocketError(w: WebSocket): Promise<void> }).webSocketError(ws);
    });
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_offline' && e.desktopId === 'desk-err'));
    host3.ws.close();
  });

  it('hibernation: host disconnect immediately after eviction still emits desktop_offline and closes agent', async () => {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-hib-host-close`]);
    const agent = await openDesktopWs('/v1/desktop/desk-hib-host-close/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-hib-host-close`,
    ]);
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent'));
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: 'sess-hib-host-close' }));
    await waitFor(() => agent.texts.some((t) => JSON.parse(t).t === 'ready'));

    // Evict DO, then close host without any prior waking message
    await evictDurableObject(desktopStub('desk-hib-host-close'));
    host.ws.close(1000, 'hibernated bye');

    await waitFor(() => agent.closeInfo() !== null);
    expect(agent.texts.some((t) => JSON.parse(t).error === 'desktop_offline')).toBe(true);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_offline' && e.desktopId === 'desk-hib-host-close'));
    const left = await runInDurableObject(desktopStub('desk-hib-host-close'), async (_i, state) => ({
      keys: (await state.storage.list()).size,
      alarm: await state.storage.getAlarm(),
    }));
    expect(left).toEqual({ keys: 0, alarm: null });
  });

  it('hibernation: agent disconnect immediately after eviction starts graceMs and notifies host after grace expires', async () => {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-hib-agent-close`]);
    const agent = await openDesktopWs('/v1/desktop/desk-hib-agent-close/agent', [
      DESKTOP_SUBPROTOCOL,
      `${DESKTOP_SECRET_PREFIX}sess-hib-agent-close`,
    ]);
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent'));
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: 'sess-hib-agent-close' }));
    await waitFor(() => agent.texts.some((t) => JSON.parse(t).t === 'ready'));

    // Evict DO, then close agent without any prior waking message
    await evictDurableObject(desktopStub('desk-hib-agent-close'));
    agent.ws.close(1000, 'agent gone');

    await waitForAsync(async () => {
      const rec = await runInDurableObject(desktopStub('desk-hib-agent-close'), async (_i, state) =>
        state.storage.get<DesktopHubRecord>('rec'),
      );
      return rec?.session?.agentDownSince !== null && rec?.session?.agentDownSince !== undefined;
    });

    probe.offset += DESKTOP_LIMITS.graceMs + 1;
    await runDurableObjectAlarm(desktopStub('desk-hib-agent-close'));
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent_gone'));
    await waitFor(() =>
      probe.events.some((e) => e.name === 'desktop_session_closed' && e.sessionId === 'sess-hib-agent-close'),
    );
    host.ws.close();
  });

  it('hibernation: warm pong persists hostLastSeen across eviction so host is not killed as idle', async () => {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}desk-hib-pong`]);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_online' && e.desktopId === 'desk-hib-pong'));

    // Trigger ping via alarm, then reply with pong while DO is warm
    probe.offset += DESKTOP_LIMITS.heartbeatMs + 1;
    await runDurableObjectAlarm(desktopStub('desk-hib-pong'));
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'ping'));

    host.ws.send(JSON.stringify({ t: 'pong' }));
    // Wait until pong has been processed and persisted
    const tAfterConnect = Date.now();
    await waitForAsync(async () => {
      const rec = await runInDurableObject(desktopStub('desk-hib-pong'), async (_i, state) =>
        state.storage.get<DesktopHubRecord>('rec'),
      );
      return (rec?.hostLastSeen ?? 0) >= tAfterConnect + DESKTOP_LIMITS.heartbeatMs;
    });

    // Evict DO, then advance past initial idleMs (still within heartbeatMs of idle from pong)
    await evictDurableObject(desktopStub('desk-hib-pong'));
    probe.offset = DESKTOP_LIMITS.idleMs + 1;
    await runDurableObjectAlarm(desktopStub('desk-hib-pong'));

    // Host must remain online and receive another ping, not be closed as idle
    await waitFor(() => host.texts.filter((t) => JSON.parse(t).t === 'ping').length >= 2);
    expect(host.closeInfo()).toBeNull();
    expect(probe.events.some((e) => e.name === 'desktop_offline' && e.desktopId === 'desk-hib-pong')).toBe(false);

    host.ws.close();
  });
});

// Type-check helper import usage
export type _GrantCheck = DesktopAgentGrant;

describe('DesktopHubDO kill switch (closeDesktopHub)', () => {
  async function liveSession(id: string) {
    const host = await openDesktopWs('/v1/desktop/host', [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}${id}`]);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_online' && e.desktopId === id));
    const agent = await openDesktopWs(`/v1/desktop/${id}/agent`, [DESKTOP_SUBPROTOCOL, `${DESKTOP_SECRET_PREFIX}sess-${id}`]);
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent'));
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: `sess-${id}` }));
    await waitFor(() => agent.texts.some((t) => JSON.parse(t).t === 'ready'));
    return { host, agent };
  }

  it("'agent' closes the live agent with the error and keeps the host", async () => {
    const { host, agent } = await liveSession('desk-kill-a');
    agent.ws.send(new Uint8Array([1, 2, 3]));
    await waitFor(() => host.binaries.length === 1);
    await closeDesktopHub(env.DESKTOP_HUB!, 'desk-kill-a', 'agent', 'relay_quota_exceeded');
    await waitFor(() => agent.closeInfo() !== null);
    expect(agent.texts.map((t) => JSON.parse(t))).toContainEqual({ t: 'closed', error: 'relay_quota_exceeded' });
    await waitFor(() => host.texts.some((t) => JSON.parse(t).t === 'agent_gone'));
    expect(JSON.parse(host.texts.at(-1)!)).toEqual({ t: 'agent_gone', sessionId: 'sess-desk-kill-a', reason: 'relay_quota_exceeded' });
    expect(host.closeInfo()).toBeNull();
    expect(probe.events.filter((e) => e.name === 'desktop_usage' && e.desktopId === 'desk-kill-a')).toMatchObject([{ bytes: 3 }]);
    expect(probe.events.find((e) => e.name === 'desktop_session_closed' && e.desktopId === 'desk-kill-a')).toMatchObject({
      error: 'relay_quota_exceeded',
      bytesToHost: 3,
    });
    host.ws.close();
  });

  it("'all' closes the agent and the host (4403) and clears storage", async () => {
    const { host, agent } = await liveSession('desk-kill-all');
    await evictDurableObject(desktopStub('desk-kill-all'));
    await closeDesktopHub(env.DESKTOP_HUB!, 'desk-kill-all', 'all', 'desktop_denied');
    await waitFor(() => agent.closeInfo() !== null && host.closeInfo() !== null);
    expect(agent.texts.map((t) => JSON.parse(t))).toContainEqual({ t: 'closed', error: 'desktop_denied' });
    expect(host.closeInfo()!.code).toBe(4403);
    await waitFor(() => probe.events.some((e) => e.name === 'desktop_offline' && e.desktopId === 'desk-kill-all'));
    const left = await runInDurableObject(desktopStub('desk-kill-all'), async (_i, state) => ({
      keys: (await state.storage.list()).size,
      alarm: await state.storage.getAlarm(),
    }));
    expect(left).toEqual({ keys: 0, alarm: null });
    // A later agent finds the desktop offline
    const late = await openDesktopWs('/v1/desktop/desk-kill-all/agent', [DESKTOP_SUBPROTOCOL, `${DESKTOP_SECRET_PREFIX}sess-late`]);
    await waitFor(() => late.closeInfo() !== null);
    expect(late.texts.map((t) => JSON.parse(t))).toContainEqual({ t: 'closed', error: 'desktop_offline' });
  });

  it('is a no-op for an unknown desktop and validates its input', async () => {
    await closeDesktopHub(env.DESKTOP_HUB!, 'desk-kill-none', 'all', 'desktop_denied');
    const stub = desktopStub('desk-kill-none');
    expect((await stub.fetch('https://desktop-hub/close', { method: 'POST', body: '{"target":"x","error":"desktop_denied"}' })).status).toBe(400);
    expect((await stub.fetch('https://desktop-hub/close', { method: 'POST', body: '{"target":"all","error":"nope"}' })).status).toBe(400);
    expect((await stub.fetch('https://desktop-hub/close', { method: 'POST', body: 'not json' })).status).toBe(400);
    expect((await stub.fetch('https://desktop-hub/close')).status).toBe(404);
    expect((await stub.fetch('https://desktop-hub/other', { method: 'POST' })).status).toBe(404);
    await expect(closeDesktopHub(env.DESKTOP_HUB!, 'desk-kill-none', 'x' as 'all', 'desktop_denied')).rejects.toThrow(/400/);
  });

  it('the public Worker never routes to the close endpoint', async () => {
    const { host, agent } = await liveSession('desk-kill-pub');
    for (const path of ['/close', '/v1/desktop/close', '/v1/desktop/desk-kill-pub/close', '/v1/desktop/desk-kill-pub/agent/close']) {
      const res = await exports.default.fetch(new Request(`${BASE}${path}`, { method: 'POST', body: '{"target":"all","error":"desktop_denied"}' }));
      expect(res.status).toBe(404);
    }
    // The agent route with a POST body is still only an upgrade route
    const res = await exports.default.fetch(
      new Request(`${BASE}/v1/desktop/desk-kill-pub/agent`, { method: 'POST', body: '{"target":"all","error":"desktop_denied"}' }),
    );
    expect(res.status).toBe(426);
    expect(host.closeInfo()).toBeNull();
    expect(agent.closeInfo()).toBeNull();
    host.ws.close();
  });
});
