import { describe, it, expect, afterEach } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { WebSocket as WsClient } from 'ws';
import { b64urlEncode, createDesktopEphemeralKey, DESKTOP_SUBPROTOCOL, RELAY_SUBPROTOCOL } from '@velmlabs/unstuck-protocol';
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
  });
  stops.push(() => relay.close());
  return {
    relay,
    store,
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
      credential: string;
    };
    expect(conn.relayUrl).toBe('wss://relay.example.com');
    expect(conn.desktopPublicKey).toBe(desktopPub);
    expect(conn.credential).toMatch(/^uds_[A-Za-z0-9_-]{43}$/);

    // (a) Before desktop session is attached, takeover authorizer rejects the credential
    const takeoverBefore = connectWs(`${s.ws}/agent/TAKEOVER_PRE_000000001`, [RELAY_SUBPROTOCOL, `key.${conn.credential}`]);
    expect((await takeoverBefore.closePromise).code).toBe(4401);

    // (d) Aborted WS upgrade (missing unstuck-desktop.1) is refused, does NOT activate/leak credential, and does NOT consume the grant
    const badProtoHost = connectWs(`${s.ws}/v1/desktop/host`, [`dtok.${token}`]);
    await expect(badProtoHost.opened).rejects.toThrow();
    const badProtoAgent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [`dsec.${conn.secret}`]);
    await expect(badProtoAgent.opened).rejects.toThrow();
    expect(s.desktops.isCredentialActive(conn.credential)).toBe(false);

    // Agent connects via /v1/desktop/:id/agent (never echoes dsec)
    const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    await agent.opened;
    expect(agent.negotiatedProtocol()).toBe(DESKTOP_SUBPROTOCOL);

    // Secret is single-use
    const reuse = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    expect((await reuse.closePromise).code).toBe(4401);

    // (b) Takeover authorizer accepts the session credential while desktop session is live
    const takeoverLive = connectWs(`${s.ws}/agent/TAKEOVER_LIVE_00000001`, [RELAY_SUBPROTOCOL, `key.${conn.credential}`]);
    await takeoverLive.opened;
    await new Promise((r) => setTimeout(r, 30));
    expect(takeoverLive.closed()).toBeNull();
    takeoverLive.ws.close(1000);
    await takeoverLive.closePromise;

    // Host receives agent grant with keyName, keyHint, agentPublicKey, credential, profile
    await waitFor(() => host.messages.length >= 1);
    const grantMsg = JSON.parse(host.messages[0] as string);
    expect(grantMsg).toEqual({
      t: 'agent',
      sessionId: conn.sessionId,
      keyName: 'ci-bot',
      keyHint: '…1234',
      agentPublicKey: agentPub,
      credential: conn.credential,
      profile: 'work',
    });

    // Host accepts -> agent gets ready -> binary forwards both ways
    host.ws.send(JSON.stringify({ t: 'accept', sessionId: conn.sessionId }));
    await waitFor(() => agent.messages.length >= 1);
    expect(JSON.parse(agent.messages[0] as string)).toEqual({ t: 'ready' });

    agent.ws.send(Buffer.from([1, 2, 3, 4]));
    await waitFor(() => host.messages.length >= 2);
    expect(Array.from(host.messages[1] as Uint8Array)).toEqual([1, 2, 3, 4]);

    // (c) Host ends desktop session -> desktop_session_closed fires -> takeover credential is immediately rejected
    host.ws.send(JSON.stringify({ t: 'end', sessionId: conn.sessionId, error: 'desktop_stopped' }));
    await agent.closePromise;
    await waitFor(() => s.events.some((e) => e.name === 'desktop_session_closed'));

    const takeoverAfter = connectWs(`${s.ws}/agent/TAKEOVER_DEAD_00000001`, [RELAY_SUBPROTOCOL, `key.${conn.credential}`]);
    expect((await takeoverAfter.closePromise).code).toBe(4401);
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

  it('refuses bad WS host/agent auth and revokes credential on desktop_offline', async () => {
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
    const conn = (await connRes.json()) as { secret: string; credential: string };

    // Wrong desktopId returns 4403 and revokes
    const wrongIdConn = await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
      method: 'POST',
      headers: { authorization: 'Bearer plain-key-9876' },
      body: JSON.stringify({ agentPublicKey: await validPubKey() }),
    });
    const wrongIdBody = (await wrongIdConn.json()) as { secret: string; credential: string };
    const wrongAgent = connectWs(`${s.ws}/v1/desktop/dsk_other/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${wrongIdBody.secret}`]);
    expect((await wrongAgent.closePromise).code).toBe(4403);

    const agent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${conn.secret}`]);
    await agent.closePromise;
    expect(JSON.parse(agent.messages[0] as string)).toEqual({ t: 'closed', error: 'desktop_offline' });

    const takeover = connectWs(`${s.ws}/agent/TAKEOVER_OFFL_00000001`, [RELAY_SUBPROTOCOL, `key.${conn.credential}`]);
    expect((await takeover.closePromise).code).toBe(4401);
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
    ).json()) as { secret: string; credential: string; relayUrl: string };
    expect(c1.relayUrl).toBe(`ws://127.0.0.1:${s.relay.port}`);

    const c2 = (await (
      await fetch(`${s.http}/v1/desktops/${desktopId}/connect`, {
        method: 'POST',
        headers: { authorization: 'Bearer secret-key-1234' },
        body: JSON.stringify({ agentPublicKey: await validPubKey() }),
      })
    ).json()) as { secret: string; credential: string };

    clock += 61_000;
    const expiredAgent = connectWs(`${s.ws}/v1/desktop/${desktopId}/agent`, [DESKTOP_SUBPROTOCOL, `dsec.${c1.secret}`]);
    expect((await expiredAgent.closePromise).code).toBe(4401);
    expect(s.desktops.isCredentialActive(c1.credential)).toBe(false);

    s.desktops.prune();
    expect(s.desktops.isCredentialActive(c2.credential)).toBe(false);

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
