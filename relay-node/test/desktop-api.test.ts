import { describe, it, expect, afterEach } from 'vitest';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { WebSocket as WsClient } from 'ws';
import {
  b64urlEncode,
  createDesktopEphemeralKey,
  DESKTOP_LIMITS,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  RELAY_SUBPROTOCOL,
  tagFrame,
} from '@velmlabs/unstuck-protocol';
import { createKeyAuthorizer, type RelayEvent } from '@velmlabs/unstuck-relay-core';
import { createNodeRelay } from '../src/server';
import { openDesktopStore } from '../src/desktop-store';
import { createDesktopApi, parseAgentKeys } from '../src/desktop-api';
import { waitFor } from './helpers';

const viewerDir = path.join(path.dirname(createRequire(import.meta.url).resolve('@velmlabs/unstuck-viewer/package.json')), 'dist');

const stops: (() => Promise<void>)[] = [];
const dirs: string[] = [];

function tmpDir(): string {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-desktop-api-'));
  dirs.push(d);
  return d;
}

afterEach(async () => {
  for (const s of stops.splice(0).reverse()) await s().catch(() => {});
  for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

async function validPubKey(): Promise<string> {
  return (await createDesktopEphemeralKey()).publicKey;
}

async function setup(opts: {
  agentKeysRaw?: string;
  open?: boolean;
  withStore?: boolean;
  publicUrl?: string;
  now?: () => number;
  desktopCheckMs?: number;
} = {}) {
  const now = opts.now ?? Date.now;
  const dir = opts.withStore === false ? undefined : tmpDir();
  const store = dir ? openDesktopStore(dir, { now }) : undefined;
  const agentKeys = parseAgentKeys(opts.open ? undefined : (opts.agentKeysRaw ?? 'ci-bot:secret-key-1234, plain-key-9876'));
  const desktops = createDesktopApi({
    store,
    agentKeys,
    open: opts.open,
    publicUrl: opts.publicUrl,
    now,
  });
  const events: RelayEvent[] = [];
  const relay = await createNodeRelay({
    port: 0,
    host: '127.0.0.1',
    viewerDir,
    authorize: createKeyAuthorizer(opts.open ? { open: true } : { keys: agentKeys.map((k) => k.key) }),
    desktops,
    onEvent: (e) => void events.push(e),
    now,
    sweepMs: 50,
    desktopCheckMs: opts.desktopCheckMs,
  });
  stops.push(() => relay.close());
  return {
    relay,
    store,
    storeFile: dir ? path.join(dir, 'desktops.json') : undefined,
    desktops,
    events,
    http: `http://127.0.0.1:${relay.port}`,
    ws: `ws://127.0.0.1:${relay.port}`,
  };
}

function connectWs(url: string, protocols: string[]) {
  const ws = new WsClient(url, protocols);
  const messages: (string | Uint8Array)[] = [];
  let closed: { code: number; reason: string } | null = null;
  let negotiatedProtocol: string | undefined;

  ws.on('upgrade', (res) => {
    negotiatedProtocol = res.headers['sec-websocket-protocol'];
  });
  ws.on('message', (data: Buffer, isBinary: boolean) => {
    messages.push(isBinary ? new Uint8Array(data) : data.toString('utf8'));
  });
  ws.on('close', (code, reason) => {
    closed = { code, reason: reason.toString('utf8') };
  });

  const opened = new Promise<void>((res, rej) => {
    ws.once('open', () => res());
    ws.once('error', (err) => rej(err));
  });
  const closePromise = new Promise<{ code: number; reason: string }>((res) => {
    ws.once('close', (code, reason) => res({ code, reason: reason.toString('utf8') }));
  });

  stops.push(async () => {
    if (ws.readyState === WsClient.OPEN || ws.readyState === WsClient.CONNECTING) ws.terminate();
  });

  return {
    ws,
    messages,
    opened,
    closePromise,
    closed: () => closed,
    negotiatedProtocol: () => negotiatedProtocol,
  };
}

describe('parseAgentKeys', () => {
  it('parses name:key entries and assigns key …<last4> to plain keys', () => {
    expect(parseAgentKeys('ci:my-secret-1234, plain-abcd, x, bot:has:colon:9999')).toEqual([
      { name: 'ci', key: 'my-secret-1234', hint: '…1234' },
      { name: 'key …abcd', key: 'plain-abcd', hint: '…abcd' },
      { name: 'key …x', key: 'x', hint: '…x' },
      { name: 'bot', key: 'has:colon:9999', hint: '…9999' },
    ]);
    expect(parseAgentKeys(undefined)).toEqual([]);
    expect(parseAgentKeys('  ,  ')).toEqual([]);
  });
});

describe('desktop pairing and agent HTTP API', () => {
  it('pairs via POST /v1/desktop/pair and validates code and publicKey', async () => {
    const s = await setup();
    const { desktopId, code } = s.store!.add('Studio Mac');
    const pub = await validPubKey();

    // Invalid JSON / missing pubkey / wrong pubkey
    expect((await fetch(`${s.http}/v1/desktop/pair`, { method: 'POST', body: 'not-json' })).status).toBe(400);
    expect((await fetch(`${s.http}/v1/desktop/pair`, { method: 'POST', body: JSON.stringify({ code, publicKey: 'bad' }) })).status).toBe(400);
    expect((await fetch(`${s.http}/v1/desktop/pair`, { method: 'POST', body: JSON.stringify({ code: 'ZZZZZZZZ', publicKey: pub }) })).status).toBe(401);

    // Valid pair
    const res = await fetch(`${s.http}/v1/desktop/pair`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ code, publicKey: pub }),
    });
    expect(res.status).toBe(200);
    const body = (await res.json()) as { desktopId: string; token: string };
    expect(body.desktopId).toBe(desktopId);
    expect(body.token).toMatch(/^udt_/);

    // Code reuse fails
    const reuse = await fetch(`${s.http}/v1/desktop/pair`, {
      method: 'POST',
      body: JSON.stringify({ code, publicKey: pub }),
    });
    expect(reuse.status).toBe(401);
  });

  it('GET /v1/desktops requires Bearer key and reflects live online status', async () => {
    const s = await setup();
    const { desktopId, code } = s.store!.add('Desk');
    const pub = await validPubKey();
    const { token } = s.store!.pair(code, pub)!;

    expect((await fetch(`${s.http}/v1/desktops`)).status).toBe(401);
    expect((await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer wrong' } })).status).toBe(401);

    const list1 = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer secret-key-1234' } });
    expect(list1.status).toBe(200);
    expect(await list1.json()).toEqual([{ id: desktopId, name: 'Desk', online: false }]);

    // Host connects via /v1/desktop/host without echoing dtok
    const host = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, `dtok.${token}`]);
    await host.opened;
    expect(host.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL);

    const list2 = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer plain-key-9876' } });
    expect(await list2.json()).toEqual([{ id: desktopId, name: 'Desk', online: true }]);

    host.ws.close(1000);
    await host.closePromise;
    await waitFor(() => s.events.some((e) => e.name === 'desktop_offline'));

    const list3 = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer secret-key-1234' } });
    expect(await list3.json()).toEqual([{ id: desktopId, name: 'Desk', online: false }]);
  });

  it('connects agent to host, forwards profile & binary, and scopes session credential to desktop session lifetime', async () => {
    const s = await setup({ publicUrl: 'https://relay.example.com/' });
    const { desktopId, code } = s.store!.add('MacBook');
    const desktopPub = await validPubKey();
    const { token } = s.store!.pair(code, desktopPub)!;

    const host = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, `dtok.${token}`]);
    await host.opened;

    // Validate agentPublicKey & desktop existence on /connect
    const badKey = b64urlEncode(new Uint8Array(65).fill(0x02)); // wrong leading byte
    expect(
      (
        await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: JSON.stringify({ agentPublicKey: badKey }),
        })
      ).status,
    ).toBe(400);
    expect(
      (
        await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: JSON.stringify({}),
        })
      ).status,
    ).toBe(400);
    expect(
      (
        await fetch(`${s.http}/v1/desktops/dsk_unknown/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: JSON.stringify({ agentPublicKey: await validPubKey() }),
        })
      ).status,
    ).toBe(404);

    // Valid /connect
    const agentPub = await validPubKey();
    const connRes = await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer secret-key-1234', 'content-type': 'application/json' },
      body: JSON.stringify({ agentPublicKey: agentPub, profile: 'work' }),
    });
    expect(connRes.status).toBe(200);
    const conn = (await connRes.json()) as {
      relayUrl: string;
      sessionId: string;
      secret: string;
      desktopPublicKey: string;
    };
    expect(conn.relayUrl).toBe('wss://relay.example.com');
    expect(conn.desktopPublicKey).toBe(desktopPub);
    // The session credential goes to the desktop only (in the `agent` message), never to the agent
    expect(Object.keys(conn).sort()).toEqual(['desktopPublicKey', 'protocol', 'relayUrl', 'secret', 'sessionId']);

    // (d) Aborted WS upgrade (missing unstuck-desktop.1) is refused and does NOT consume the grant
    const badProtoHost = connectWs(`${s.ws}/v1/desktop/host`, [`dtok.${token}`]);
    await expect(badProtoHost.opened).rejects.toThrow();
    const badProtoAgent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [`dsec.${conn.secret}`]);
    await expect(badProtoAgent.opened).rejects.toThrow();

    // Agent connects via /v1/desktop/:id/agent (never echoes dsec)
    const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    await agent.opened;
    expect(agent.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL);

    // Host receives agent grant with keyName, keyHint, keyId, agentPublicKey, credential, profile
    await waitFor(() => host.messages.length >= 1);
    const grantMsg = JSON.parse(host.messages[0] as string);
    expect(grantMsg).toEqual({
      t: 'agent',
      sessionId: conn.sessionId,
      keyName: 'ci-bot',
      keyHint: '…1234',
      keyId: crypto.createHash('sha256').update('secret-key-1234').digest('hex').slice(0, 16),
      agentPublicKey: agentPub,
      credential: expect.stringMatching(/^uds_[A-Za-z0-9_-]{43}$/),
      profile: 'work',
    });
    const credential = grantMsg.credential as string;

    // (a) Before the desktop accepts, takeover authorizer rejects the credential
    const takeoverBefore = connectWs(`${s.ws}/agent/TAKEOVER_PRE_000000001`, [RELAY_SUBPROTOCOL, `key.${credential}`]);
    expect((await takeoverBefore.closePromise).code).toBe(4401);
    expect(s.desktops.isCredentialActive(credential)).toBe(false);

    // Host accepts -> agent gets ready -> binary forwards both ways
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
    await waitFor(() => agent.messages.length >= 1);
    expect(JSON.parse(agent.messages[0] as string)).toEqual({ t: 'ready' });

    // (b) Takeover authorizer accepts the session credential while the accepted desktop session is live
    const takeoverLive = connectWs(`${s.ws}/agent/TAKEOVER_LIVE_00000001`, [RELAY_SUBPROTOCOL, `key.${credential}`]);
    await takeoverLive.opened;
    await new Promise((r) => setTimeout(r, 30));
    expect(takeoverLive.closed()).toBeNull();
    takeoverLive.ws.close(1000);
    await takeoverLive.closePromise;

    agent.ws.send(Buffer.from([1, 2, 3, 4]));
    await waitFor(() => host.messages.length >= 2);
    expect(Array.from(host.messages[1] as Uint8Array)).toEqual([1, 2, 3, 4]);

    // (c) Host ends desktop session -> desktop_session_closed fires -> takeover credential is immediately rejected
    host.ws.send(JSON.stringify({ t: 'end', sessionId: conn.sessionId, error: 'desktop_stopped' }));
    await agent.closePromise;
    await waitFor(() => s.events.some((e) => e.name === 'desktop_session_closed'));

    const takeoverAfter = connectWs(`${s.ws}/agent/TAKEOVER_DEAD_00000001`, [RELAY_SUBPROTOCOL, `key.${credential}`]);
    expect((await takeoverAfter.closePromise).code).toBe(4401);
    // The connect secret dies with the session
    const reuse = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    expect((await reuse.closePromise).code).toBe(4401);
  });

  it('refuses desktops in open mode with 403 desktops need UNSTUCK_AGENT_KEYS', async () => {
    const s = await setup({ open: true });
    const listRes = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer anything' } });
    expect(listRes.status).toBe(403);
    expect(await listRes.text()).toContain('desktops need UNSTUCK_AGENT_KEYS');

    const connRes = await fetch(`${s.http}/v1/desktops/dsk_123/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer anything' },
      body: JSON.stringify({ agentPublicKey: await validPubKey() }),
    });
    expect(connRes.status).toBe(403);
    expect(await connRes.text()).toContain('desktops need UNSTUCK_AGENT_KEYS');
  });

  it('refuses bad WS host/agent auth and revokes the connect secret on desktop_offline', async () => {
    const s = await setup();
    const { desktopId, code } = s.store!.add('OfflineDesk');
    const desktopPub = await validPubKey();
    s.store!.pair(code, desktopPub);

    // Host without token / bad token
    const noTok = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL]);
    expect((await noTok.closePromise).code).toBe(4401);
    const badTok = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, 'dtok.nope']);
    expect((await badTok.closePromise).code).toBe(4401);

    // Agent without secret
    const noSec = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL]);
    expect((await noSec.closePromise).code).toBe(4401);

    // Connect when host is offline -> agent receives desktop_offline and credential is revoked
    const connRes = await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer plain-key-9876' },
      body: JSON.stringify({ agentPublicKey: await validPubKey() }),
    });
    const conn = (await connRes.json()) as { secret: string };

    // Wrong desktopId returns 4403 and revokes
    const wrongIdConn = await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer plain-key-9876' },
      body: JSON.stringify({ agentPublicKey: await validPubKey() }),
    });
    const wrongIdBody = (await wrongIdConn.json()) as { secret: string };
    const wrongAgent = connectWs(`${s.ws}/v1/desktop/dsk_other/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${wrongIdBody.secret}`]);
    expect((await wrongAgent.closePromise).code).toBe(4403);

    const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    await agent.closePromise;
    expect(JSON.parse(agent.messages[0] as string)).toEqual({ t: 'closed', error: 'desktop_offline' });

    const again = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    expect((await again.closePromise).code).toBe(4401);
  });

  it('handles expired connect secrets, pruning, invalid profiles, oversize bodies, and disabled store', async () => {
    let clock = 10_000_000;
    const s = await setup({ now: () => clock });
    const { desktopId, code } = s.store!.add('ClockDesk');
    const desktopPub = await validPubKey();
    const { token } = s.store!.pair(code, desktopPub)!;

    // Invalid profile & oversize body & empty body & array JSON
    expect(
      (
        await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: JSON.stringify({ agentPublicKey: await validPubKey(), profile: 123 }),
        })
      ).status,
    ).toBe(400);
    expect(
      (
        await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: 'x'.repeat(20_000),
        })
      ).status,
    ).toBe(400);
    expect(
      (
        await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
        })
      ).status,
    ).toBe(400);
    expect(
      (
        await fetch(`${s.http}/v1/desktop/pair`, {
          method: 'POST',
          body: '[]',
        })
      ).status,
    ).toBe(400);
    expect((await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, { method: 'POST' })).status).toBe(401);

    // Connect secret expires after 60s on redeem and on prune
    const c1 = (await (
      await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
        method: 'POST',
        headers: { authorization: 'Bearer secret-key-1234' },
        body: JSON.stringify({ agentPublicKey: await validPubKey() }),
      })
    ).json()) as { secret: string; relayUrl: string };
    expect(c1.relayUrl).toBe(`ws://127.0.0.1:${s.relay.port}`);

    const c2 = (await (
      await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
        method: 'POST',
        headers: { authorization: 'Bearer secret-key-1234' },
        body: JSON.stringify({ agentPublicKey: await validPubKey() }),
      })
    ).json()) as { secret: string };

    clock += 61_000;
    const expiredAgent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${c1.secret}`]);
    expect((await expiredAgent.closePromise).code).toBe(4401);

    s.desktops.prune();
    clock -= 61_000; // pruned grants stay gone even if the clock went back
    const prunedAgent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${c2.secret}`]);
    expect((await prunedAgent.closePromise).code).toBe(4401);
    clock += 61_000;

    // Host + agent connect and agent closes cleanly
    const host = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, `dtok.${token}`]);
    await host.opened;
    const c3 = (await (
      await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
        method: 'POST',
        headers: { authorization: 'Bearer secret-key-1234' },
        body: JSON.stringify({ agentPublicKey: await validPubKey() }),
      })
    ).json()) as { secret: string; sessionId: string };
    const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${c3.secret}`]);
    await agent.opened;
    agent.ws.close(1000);
    await agent.closePromise;

    // Without store (UNSTUCK_DATA_DIR unset), desktop routes return 404
    const noStore = await setup({ withStore: false });
    expect((await fetch(`${noStore.http}/v1/desktops`, { headers: { authorization: 'Bearer secret-key-1234' } })).status).toBe(404);
    expect((await fetch(`${noStore.http}/v1/desktop/pair`, { method: 'POST', body: '{}' })).status).toBe(404);
    expect(
      (
        await fetch(`${noStore.http}/v1/desktops/dsk_1/connect`, {
          method: 'POST',
          headers: { authorization: 'Bearer secret-key-1234' },
          body: '{}',
        })
      ).status,
    ).toBe(404);
    await expect(connectWs(`${noStore.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, 'dtok.x']).opened).rejects.toThrow();
    await expect(connectWs(`${noStore.ws}/v1/desktop/dsk_1/agent`, [DESKTOP_SUBPROTOCOL, 'dsec.x']).opened).rejects.toThrow();
  });
});

async function liveSession(s: Awaited<ReturnType<typeof setup>>, name = 'Live') {
  const { desktopId, code } = s.store!.add(name);
  const { token } = s.store!.pair(code, await validPubKey())!;
  const host = connectWs(`${s.ws}/v1/desktop/host`, [DESKTOP_SUBPROTOCOL, `dtok.${token}`]);
  await host.opened;
  const conn = (await (
    await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer secret-key-1234' },
      body: JSON.stringify({ agentPublicKey: await validPubKey() }),
    })
  ).json()) as { secret: string; sessionId: string };
  const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
  await agent.opened;
  await waitFor(() => host.messages.length >= 1);
  const credential = JSON.parse(host.messages[0] as string).credential as string;
  host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
  await waitFor(() => agent.messages.length >= 1);
  return { desktopId, token, host, agent, conn, credential };
}

const texts = (m: (string | Uint8Array)[]) => m.filter((x): x is string => typeof x === 'string').map((x) => JSON.parse(x));

describe('desktop fixes', () => {
  it('an agent can re-attach with the same connect secret within the grace period', async () => {
    const s = await setup();
    const { desktopId, host, agent, conn, credential } = await liveSession(s);
    agent.ws.close(1000);
    await agent.closePromise;

    const again = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    await again.opened;
    await waitFor(() => again.messages.length >= 1);
    expect(texts(again.messages)).toEqual([{ t: 'ready' }]);
    again.ws.send(Buffer.from([7, 7]));
    await waitFor(() => host.messages.some((m) => m instanceof Uint8Array));
    expect(texts(host.messages).filter((m) => m.t === 'agent_gone')).toEqual([]);
    expect(s.desktops.isCredentialActive(credential)).toBe(true);

    // A secret for another desktop is still refused
    const wrong = connectWs(`${s.ws}/v1/desktop/dsk_other/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    expect((await wrong.closePromise).code).toBe(4403);
    again.ws.close(1000);
  });

  it('a connect secret refused as desktop_busy is revoked', async () => {
    const s = await setup();
    const { desktopId } = await liveSession(s);
    const conn2 = (await (
      await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
        method: 'POST',
        headers: { authorization: 'Bearer plain-key-9876' },
        body: JSON.stringify({ agentPublicKey: await validPubKey() }),
      })
    ).json()) as { secret: string };
    const busy = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn2.secret}`]);
    await busy.closePromise;
    expect(texts(busy.messages)).toEqual([{ t: 'closed', error: 'desktop_busy' }]);
    const retry = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn2.secret}`]);
    expect((await retry.closePromise).code).toBe(4401);
  });

  it('relay.closeDesktop ends the session or every connection of a desktop', async () => {
    const s = await setup();
    const { desktopId, host, agent, conn, credential } = await liveSession(s);
    s.relay.closeDesktop(desktopId, 'agent', 'desktop_denied');
    await agent.closePromise;
    expect(texts(agent.messages).at(-1)).toEqual({ t: 'closed', error: 'desktop_denied' });
    await waitFor(() => texts(host.messages).some((m) => m.t === 'agent_gone'));
    expect(texts(host.messages).at(-1)).toEqual({ t: 'agent_gone', sessionId: conn.sessionId, reason: 'desktop_denied' });
    expect(s.desktops.isCredentialActive(credential)).toBe(false);
    expect(host.closed()).toBeNull();

    s.relay.closeDesktop(desktopId, 'all', 'desktop_denied');
    expect((await host.closePromise).code).toBe(4403);
    s.relay.closeDesktop('dsk_unknown', 'all', 'desktop_denied'); // no-op
    const list = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer secret-key-1234' } });
    expect(await list.json()).toEqual([{ id: desktopId, name: 'Live', online: false }]);
  });

  it('removing a desktop from the store (e.g. by the CLI) drops its live sockets', async () => {
    const s = await setup({ desktopCheckMs: 20 });
    const { host, agent } = await liveSession(s, 'Doomed');
    const other = await liveSession(s, 'Kept');
    // Another process (the CLI) removes it
    expect(openDesktopStore(path.dirname(s.storeFile!)).remove('Doomed')).toBe(true);
    expect((await host.closePromise).code).toBe(4403);
    await agent.closePromise;
    expect(texts(agent.messages).at(-1)).toEqual({ t: 'closed', error: 'desktop_denied' });
    expect(other.host.closed()).toBeNull();
    expect(other.agent.closed()).toBeNull();
  });

  it('desktop key endpoints share the per-IP auth-failure limit', async () => {
    const s = await setup();
    const { code } = s.store!.add('Limited');
    const pub = await validPubKey();
    for (let i = 0; i < 4; i++) {
      expect((await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer wrong' } })).status).toBe(401);
    }
    for (let i = 0; i < 3; i++) {
      expect(
        (await fetch(`${s.http}/v1/desktops/dsk_x/connect`, { method: 'POST', headers: { authorization: 'Bearer wrong' }, body: '{}' })).status,
      ).toBe(401);
    }
    for (let i = 0; i < 3; i++) {
      expect((await fetch(`${s.http}/v1/desktop/pair`, { method: 'POST', body: JSON.stringify({ code: 'ZZZZZZZZ', publicKey: pub }) })).status).toBe(401);
    }
    // 10 failures: even valid requests from this IP are refused for the rest of the minute
    const ok = await fetch(`${s.http}/v1/desktops`, { headers: { authorization: 'Bearer secret-key-1234' } });
    expect(ok.status).toBe(429);
    expect(await ok.json()).toEqual({ error: 'rate_limited' });
    expect((await fetch(`${s.http}/v1/desktop/pair`, { method: 'POST', body: JSON.stringify({ code, publicKey: pub }) })).status).toBe(429);
    expect(
      (await fetch(`${s.http}/v1/desktops/dsk_x/connect`, { method: 'POST', headers: { authorization: 'Bearer secret-key-1234' }, body: '{}' })).status,
    ).toBe(429);
    // Takeover agent keys share the same budget
    const t = connectWs(`${s.ws}/agent/TAKEOVER_LIMIT_0000001`, [RELAY_SUBPROTOCOL, 'key.secret-key-1234']);
    expect((await t.closePromise).code).toBe(4429);
  });
});


const V1 = [DESKTOP_SUBPROTOCOL];
const V2 = [DESKTOP_SUBPROTOCOL_2, DESKTOP_SUBPROTOCOL];

/** A paired desktop with its host socket open, offering `versions`. */
async function desk(versions: string[]) {
  const s = await setup();
  const { desktopId, code } = s.store!.add('Desk');
  const { token } = s.store!.pair(code, await validPubKey())!;
  const host = connectWs(`${s.ws}/v1/desktop/host`, [...versions, `dtok.${token}`]);
  await host.opened;
  const connect = async (extra: Record<string, unknown> = {}) =>
    fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer secret-key-1234' },
      body: JSON.stringify({ agentPublicKey: await validPubKey(), ...extra }),
    });
  const agent = (secret: string, offered: string[]) =>
    connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [...offered, `dsec.${secret}`]);
  return { s, host, connect, agent };
}

type Conn = { secret: string; sessionId: string; protocol: number };

describe('mixed versions', () => {
  it('a desktop offering 2 and 1 is answered with 2', async () => {
    const d = await desk(V2);
    expect(d.host.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL_2);
  });

  it('a desktop offering only 1 is answered with 1 and an unkeyed agent connects', async () => {
    const d = await desk(V1);
    expect(d.host.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL);
    const conn = (await (await d.connect()).json()) as Conn;
    const agent = d.agent(conn.secret, V2);
    await agent.opened;
    expect(agent.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL_2);
    await waitFor(() => d.host.messages.length === 1);
    expect(texts(d.host.messages)[0]).not.toHaveProperty('keyed');
    d.host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
    await waitFor(() => agent.messages.length === 1);
    agent.ws.send(Buffer.from([1, 2]));
    await waitFor(() => d.host.messages.length === 2);
    expect(Array.from(d.host.messages[1] as Uint8Array)).toEqual([1, 2]);
  });

  it('an agent offering only 1 still connects to a version 2 desktop', async () => {
    const d = await desk(V2);
    const conn = (await (await d.connect()).json()) as Conn;
    const agent = d.agent(conn.secret, V1);
    await agent.opened;
    expect(agent.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL);
    await waitFor(() => d.host.messages.length === 1);
    expect(texts(d.host.messages)[0]).toMatchObject({ keyed: false, purpose: 'browser', channel: 1 });
    d.host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
    await waitFor(() => agent.messages.length === 1);
    agent.ws.send(Buffer.from([5]));
    await waitFor(() => d.host.messages.length === 2);
    expect(Array.from(d.host.messages[1] as Uint8Array)).toEqual([0, 0, 0, 1, 5]);
    // The largest chunk still fits with its tag.
    d.host.ws.send(tagFrame(1, new Uint8Array(DESKTOP_LIMITS.chunkMax)));
    await waitFor(() => agent.messages.length === 2);
    expect((agent.messages[1] as Uint8Array).length).toBe(DESKTOP_LIMITS.chunkMax);
  });

  it('a keyed agent socket that does not offer 2 is refused with 400 and its secret is revoked', async () => {
    const d = await desk(V2);
    const conn = (await (await d.connect({ keyed: true })).json()) as Conn;
    await expect(d.agent(conn.secret, V1).opened).rejects.toThrow(/400/);
    const retry = d.agent(conn.secret, V2);
    expect((await retry.closePromise).code).toBe(4401);
    expect(d.host.messages).toEqual([]);
  });
});

describe('keyed connect', () => {
  it('connect passes keyed and purpose to the desktop', async () => {
    const d = await desk(V2);
    const res = await d.connect({ keyed: true, purpose: 'browser' });
    expect(res.status).toBe(200);
    const conn = (await res.json()) as Conn;
    expect(conn.protocol).toBe(2);
    const agent = d.agent(conn.secret, V2);
    await agent.opened;
    await waitFor(() => d.host.messages.length === 1);
    const msg = texts(d.host.messages)[0];
    expect(msg).toMatchObject({ t: 'agent', keyed: true, purpose: 'browser' });
    // A keyed session's credential works only once the desktop admits the agent.
    d.host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
    await waitFor(() => agent.messages.length === 1);
    expect(d.s.desktops.isCredentialActive(msg.credential)).toBe(false);
    d.host.ws.send(JSON.stringify({ t: 'admitted', sessionId: conn.sessionId }));
    await waitFor(() => d.s.desktops.isCredentialActive(msg.credential));
  });

  it('computer use with a key reaches the desktop as such', async () => {
    const d = await desk(V2);
    const conn = (await (await d.connect({ keyed: true, purpose: 'computer-use' })).json()) as Conn;
    await d.agent(conn.secret, V2).opened;
    await waitFor(() => d.host.messages.length === 1);
    expect(texts(d.host.messages)[0]).toMatchObject({ keyed: true, purpose: 'computer-use' });
  });

  it('connect for computer use without a key is refused', async () => {
    const d = await desk(V2);
    for (const extra of [{ purpose: 'computer-use' }, { purpose: 'computer-use', keyed: false }]) {
      const res = await d.connect(extra);
      expect(res.status).toBe(400);
      expect(await res.json()).toEqual({ error: 'device_key_required' });
    }
  });

  it('connect refuses another purpose and a keyed that is not a boolean', async () => {
    const d = await desk(V2);
    for (const [extra, error] of [
      [{ purpose: 'shell' }, 'invalid_purpose'],
      [{ purpose: null }, 'invalid_purpose'],
      [{ purpose: ['computer-use'] }, 'invalid_purpose'],
      [{ keyed: 'true' }, 'invalid_keyed'],
      [{ keyed: 1, purpose: 'computer-use' }, 'invalid_keyed'],
      [{ keyed: null }, 'invalid_keyed'],
    ] as const) {
      const res = await d.connect(extra);
      expect(res.status).toBe(400);
      expect(await res.json()).toEqual({ error });
    }
  });
});
