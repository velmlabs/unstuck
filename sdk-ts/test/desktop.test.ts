import http from 'node:http';
import { createRequire } from 'node:module';
import { inspect } from 'node:util';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  desktopHandshakeAccept,
  exportDevicePublicKey,
  formatDeviceKey,
  keyedDesktopAccept,
  newDeviceKeyPair,
  parseDesktopPlaintext,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type HumanCheck,
} from '@velmlabs/unstuck-protocol';
import { Unstuck, UnstuckConfigError, UnstuckDesktopError, UnstuckError } from '../src/index';
import { Unstuck as EdgeUnstuck } from '../src/edge';
import { hideDeviceKey, optionEnv } from '../src/options';
import { InProcessUnstuck } from '../src/in-process';
import { scriptedEngine } from './helpers';

interface WsSocket {
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  terminate(): void;
  on(event: 'message', listener: (raw: Buffer | ArrayBuffer, isBinary: boolean) => void): void;
}
interface WsServer {
  handleUpgrade(req: http.IncomingMessage, socket: unknown, head: Buffer, cb: (ws: WsSocket) => void): void;
  close(cb?: () => void): void;
}

const reqFromHere = createRequire(import.meta.url);
const engineReq = createRequire(reqFromHere.resolve('@velmlabs/unstuck-engine/package.json'));
const { WebSocketServer } = engineReq('ws') as {
  WebSocketServer: new (opts: {
    noServer: boolean;
    handleProtocols?: (protocols: Set<string>) => string | false;
  }) => WsServer;
};

const enc = new TextEncoder();
const dec = new TextDecoder();

interface FakeRelayOptions {
  cloud?: boolean;
  desktops?: { id: string; name: string; online: boolean }[];
  refuse?: { error: DesktopError; detail?: string };
  /** The key the desktop holds; the relay then speaks version 2 for keyed requests. */
  deviceKey?: Uint8Array;
}

async function startFakeRelay(opts: FakeRelayOptions = {}) {
  const desktopKeys = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(desktopKeys.publicKey);
  const desktops = opts.desktops ?? [{ id: 'dsk_mac', name: 'Work Mac', online: true }];
  const prefix = opts.cloud ? '/api/v1/desktops' : '/v1/desktops';

  let lastConnectBody: Record<string, unknown> | null = null;
  let lastAuthHeader: string | null = null;
  let hostChannel: DesktopChannel | null = null;
  let hostHello: Uint8Array | null = null;
  let agentWs: WsSocket | null = null;
  let keyed: Awaited<ReturnType<typeof keyedDesktopAccept>> | null = null;
  let requests = 0;

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    lastAuthHeader = req.headers.authorization ?? null;
    requests++;

    if (req.method === 'GET' && url.pathname === prefix) {
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify(desktops));
      return;
    }

    const match = new RegExp(`^${prefix}/([^/]+)/connect$`).exec(url.pathname);
    if (req.method === 'POST' && match) {
      const chunks: Buffer[] = [];
      for await (const c of req) chunks.push(Buffer.from(c));
      lastConnectBody = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      const sessionId = 'ds_fake_1';
      const secret = 'secret_fake_1';
      // The desktop answers with its one-time key (the hello frame), sent right after `ready`.
      hostChannel = null;
      if (lastConnectBody!.keyed) {
        keyed = await keyedDesktopAccept({
          desktopPrivateKey: desktopKeys.privateKey,
          desktopPublicKey,
          controllerPublicKey: String(lastConnectBody!.agentPublicKey),
          ctx: { sessionId, purpose: 'browser' },
        });
        hostHello = keyed.hello;
      } else {
        keyed = null;
        ({ channel: hostChannel, hello: hostHello } = await desktopHandshakeAccept(
          desktopKeys.privateKey,
          String(lastConnectBody!.agentPublicKey),
          sessionId,
        ));
      }
      const addr = server.address() as { port: number };
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(
        JSON.stringify({
          relayUrl: `ws://127.0.0.1:${addr.port}`,
          sessionId,
          secret,
          desktopPublicKey,
          ...(opts.deviceKey ? { protocol: 2 } : {}),
        }),
      );
      return;
    }

    res.writeHead(404);
    res.end();
  });

  const wss = new WebSocketServer({
    noServer: true,
    handleProtocols: (protocols) =>
      protocols.has(DESKTOP_SUBPROTOCOL_2) ? DESKTOP_SUBPROTOCOL_2 : protocols.has(DESKTOP_SUBPROTOCOL) ? DESKTOP_SUBPROTOCOL : false,
  });

  server.on('upgrade', (req, socket, head) => {
    const protocols = (req.headers['sec-websocket-protocol'] ?? '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const known = protocols.includes(DESKTOP_SUBPROTOCOL) || protocols.includes(DESKTOP_SUBPROTOCOL_2);
    if (!known || !protocols.includes(`${DESKTOP_SECRET_PREFIX}secret_fake_1`)) {
      socket.write('HTTP/1.1 401 Unauthorized\r\n\r\n');
      socket.destroy();
      return;
    }
    wss.handleUpgrade(req, socket, head, (ws) => {
      agentWs = ws;
      if (opts.refuse) {
        ws.send(JSON.stringify({ t: 'closed', error: opts.refuse.error, detail: opts.refuse.detail }));
        ws.close(1000, opts.refuse.error);
        return;
      }
      ws.send(JSON.stringify({ t: 'ready' }));
      if (hostHello) ws.send(hostHello);
      ws.on('message', async (raw, isBinary) => {
        if (!isBinary) return;
        const buf = Buffer.isBuffer(raw) ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength) : new Uint8Array(raw as ArrayBuffer);
        if (keyed && !hostChannel) {
          const found = await keyed.identify(buf, [{ id: 'ab2c3d4e', key: opts.deviceKey! }]);
          if (!found) {
            ws.send(JSON.stringify({ t: 'closed', error: 'device_key_not_accepted' }));
            ws.close(1000, 'device_key_not_accepted');
            return;
          }
          hostChannel = found.channel;
          ws.send(found.confirm);
          for (const c of await hostChannel.seal(enc.encode(JSON.stringify({ k: 'gate', state: 'open' })))) ws.send(c);
          return;
        }
        if (!hostChannel) return;
        const pt = await hostChannel.open(buf);
        if (!pt || pt === 'pending') return;
        const msg = parseDesktopPlaintext(dec.decode(pt));
        if (msg?.k === 'cdp') {
          const m = msg.m as { id?: number; method?: string };
          const reply: DesktopPlaintext = {
            k: 'cdp',
            m: { id: m.id, result: { ok: true, method: m.method } },
          };
          const chunks = await hostChannel.seal(enc.encode(JSON.stringify(reply)));
          for (const c of chunks) ws.send(c);
        }
      });
    });
  });

  await new Promise<void>((res) => server.listen(0, '127.0.0.1', res));
  const port = (server.address() as { port: number }).port;

  return {
    httpUrl: `http://127.0.0.1:${port}`,
    wsUrl: `ws://127.0.0.1:${port}`,
    getLastConnectBody: () => lastConnectBody,
    getLastAuthHeader: () => lastAuthHeader,
    getRequests: () => requests,
    async sendHostPlaintext(plain: DesktopPlaintext) {
      if (!hostChannel || !agentWs) throw new Error('not connected');
      const chunks = await hostChannel.seal(enc.encode(JSON.stringify(plain)));
      for (const c of chunks) agentWs.send(c);
    },
    closeTunnel(error: DesktopError, detail?: string) {
      if (!agentWs) return;
      agentWs.send(JSON.stringify({ t: 'closed', error, ...(detail ? { detail } : {}) }));
      agentWs.close(1000, error);
    },
    async close() {
      agentWs?.terminate();
      await new Promise<void>((res) => wss.close(() => res()));
      await new Promise<void>((res) => server.close(() => res()));
    },
  };
}

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  while (cleanups.length) {
    await cleanups.pop()!();
  }
});

describe('Unstuck#remoteBrowser()', () => {
  it('connects via self-hosted relay, exposes /json/version, forwards profile, and exchanges CDP', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_self' });
    const rb = await unstuck.remoteBrowser({ profile: 'research' });
    cleanups.push(() => rb.close());

    expect(rb.desktop).toEqual({ id: 'dsk_mac', name: 'Work Mac' });
    expect(relay.getLastAuthHeader()).toBe('Bearer ak_self');
    expect(relay.getLastConnectBody()).toMatchObject({ profile: 'research' });

    // Discovery sits under the secret path (the HTTP form of wsEndpoint); the root /json/version doesn't hand it out.
    const httpBase = rb.wsEndpoint.replace(/^ws:/, 'http:');
    const ver = (await (await fetch(`${httpBase}/json/version`)).json()) as { webSocketDebuggerUrl: string };
    expect(ver.webSocketDebuggerUrl).toBe(rb.wsEndpoint);

    const tool = new WebSocket(rb.wsEndpoint);
    await new Promise<void>((res, rej) => {
      tool.addEventListener('open', () => res(), { once: true });
      tool.addEventListener('error', (e) => rej(e), { once: true });
    });

    const reply = new Promise<string>((res) =>
      tool.addEventListener('message', (ev) => res(String(ev.data)), { once: true }),
    );
    tool.send(JSON.stringify({ id: 42, method: 'Browser.getVersion' }));
    expect(JSON.parse(await reply)).toEqual({ id: 42, result: { ok: true, method: 'Browser.getVersion' } });
    tool.close();
  });

  it('connects via Unstuck Cloud when apiKey is set', async () => {
    const relay = await startFakeRelay({ cloud: true });
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ apiKey: 'uk_cloud', cloudApi: relay.httpUrl });
    const rb = await unstuck.remoteBrowser();
    cleanups.push(() => rb.close());

    expect(relay.getLastAuthHeader()).toBe('Bearer uk_cloud');
    expect(rb.desktop).toEqual({ id: 'dsk_mac', name: 'Work Mac' });
  });

  it('enforces the four desktop selection rules', async () => {
    const relay = await startFakeRelay({
      desktops: [
        { id: 'dsk_1', name: 'MacBook Pro', online: true },
        { id: 'dsk_2', name: 'Office Mini', online: true },
      ],
    });
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_1' });

    // Unnamed with several online -> desktop_required listing names
    await expect(unstuck.remoteBrowser()).rejects.toSatisfy((e: unknown) => {
      return (
        e instanceof UnstuckDesktopError &&
        e instanceof UnstuckError &&
        e.code === 'desktop_required' &&
        e.message.includes('MacBook Pro') &&
        e.message.includes('Office Mini')
      );
    });

    // Named (case-insensitive) -> selects that one
    const rb = await unstuck.remoteBrowser({ desktop: 'office mini' });
    cleanups.push(() => rb.close());
    expect(rb.desktop).toEqual({ id: 'dsk_2', name: 'Office Mini' });

    // None online -> desktop_offline
    const offlineRelay = await startFakeRelay({
      desktops: [{ id: 'dsk_1', name: 'Sleeping Mac', online: false }],
    });
    cleanups.push(() => offlineRelay.close());
    const unstuckOffline = new Unstuck({ relay: offlineRelay.wsUrl, agentKey: 'ak_1' });
    await expect(unstuckOffline.remoteBrowser()).rejects.toSatisfy(
      (e: unknown) => e instanceof UnstuckDesktopError && e.code === 'desktop_offline',
    );
  });

  it('surfaces desktop_busy as UnstuckDesktopError with the active key name', async () => {
    const relay = await startFakeRelay({ refuse: { error: 'desktop_busy', detail: 'prod-bot' } });
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_1' });
    await expect(unstuck.remoteBrowser()).rejects.toSatisfy((e: unknown) => {
      return (
        e instanceof UnstuckDesktopError &&
        e instanceof UnstuckError &&
        e.code === 'desktop_busy' &&
        e.message.includes('prod-bot')
      );
    });
  });

  it('closes the tool WebSocket with code 1011 and desktop_offline when host closes tunnel', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_1' });
    const rb = await unstuck.remoteBrowser();
    cleanups.push(() => rb.close());

    const tool = new WebSocket(rb.wsEndpoint);
    await new Promise<void>((res, rej) => {
      tool.addEventListener('open', () => res(), { once: true });
      tool.addEventListener('error', (e) => rej(e), { once: true });
    });

    const toolClosed = new Promise<{ code: number; reason: string }>((res) => {
      tool.addEventListener('close', (ev) => res({ code: ev.code, reason: ev.reason }), { once: true });
    });

    relay.closeTunnel('desktop_offline');
    expect(await toolClosed).toEqual({ code: 1011, reason: 'desktop_offline' });
  });

  it('delivers human_check events to listeners', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_1' });
    const rb = await unstuck.remoteBrowser();
    cleanups.push(() => rb.close());

    const received: { check: HumanCheck; viewerUrl?: string }[] = [];
    const off = rb.on('human_check', (e) => received.push(e));
    const check: HumanCheck = {
      kind: 'login',
      ruleId: 'login-form',
      evidence: ['password input'],
      url: 'https://example.com/login',
      site: 'example.com',
    };

    await relay.sendHostPlaintext({
      k: 'event',
      name: 'human_check',
      check,
      viewerUrl: 'https://view.unstuck.sh/s/abc',
    });

    await new Promise((r) => setTimeout(r, 30));
    expect(received).toEqual([{ check, viewerUrl: 'https://view.unstuck.sh/s/abc' }]);
    off();
  });

  it('supports edge build remoteBrowserTransport() round-trip without a local server', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const edge = new EdgeUnstuck({ relay: relay.wsUrl, agentKey: 'ak_edge' });
    const transport = await edge.remoteBrowserTransport();

    const got = new Promise<string>((res) => {
      transport.onmessage = (m) => res(m);
    });
    const closed = new Promise<void>((res) => {
      transport.onclose = () => res();
    });
    const checks: { check: HumanCheck; viewerUrl?: string }[] = [];
    const off = transport.on('human_check', (e) => checks.push(e));

    transport.send(JSON.stringify({ id: 9, method: 'Target.getTargets' }));
    expect(JSON.parse(await got)).toEqual({ id: 9, result: { ok: true, method: 'Target.getTargets' } });

    const check: HumanCheck = {
      kind: 'challenge',
      ruleId: 'generic',
      evidence: ['verify'],
      url: 'https://example.com',
      site: 'example.com',
    };
    await relay.sendHostPlaintext({ k: 'event', name: 'human_check', check });
    await new Promise((r) => setTimeout(r, 30));
    expect(checks).toEqual([{ check }]);
    off();

    transport.close();
    await closed;
  });

  it('throws UnstuckConfigError when neither apiKey nor relay+agentKey is configured and rethrows non-desktop errors', async () => {
    const edge = new EdgeUnstuck({});
    await expect(edge.remoteBrowser()).rejects.toBeInstanceOf(UnstuckConfigError);
    await expect(edge.remoteBrowserTransport()).rejects.toBeInstanceOf(UnstuckConfigError);

    const edgeMissingKey = new EdgeUnstuck({ relay: 'ws://127.0.0.1:9999' });
    await expect(edgeMissingKey.remoteBrowserTransport()).rejects.toBeInstanceOf(UnstuckConfigError);

    const failingFetch: typeof fetch = async () => new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 });
    const unstuck = new Unstuck({ apiKey: 'uk_bad', fetch: failingFetch });
    await expect(unstuck.remoteBrowserTransport()).rejects.toThrow(/401/);
  });

  it('closes bridge cleanly if local server startup fails and allows idempotent rb.close()', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const unstuck = new Unstuck({ relay: relay.wsUrl, agentKey: 'ak_1' });
    const rb = await unstuck.remoteBrowser();
    await rb.close();
    await rb.close(); // idempotent

    const { openRemoteBrowser } = await import('../src/desktop');
    await expect(
      openRemoteBrowser({ relay: relay.wsUrl, agentKey: 'ak_1' }, {}, undefined, async () => {
        throw new Error('bind failed');
      }),
    ).rejects.toThrow('bind failed');
  });
});

describe('a device key', () => {
  const KEY = new Uint8Array(32).fill(7);
  const LINE = formatDeviceKey('ab2c3d4e', KEY);
  const OTHER = formatDeviceKey('ab2c3d4e', new Uint8Array(32).fill(9));

  async function relayWithKey() {
    const relay = await startFakeRelay({ deviceKey: KEY });
    cleanups.push(() => relay.close());
    cleanups.push(async () => void vi.unstubAllEnvs());
    return relay;
  }

  it('comes from the deviceKey option, else UNSTUCK_DEVICE_KEY, for both entry points', async () => {
    const relay = await relayWithKey();
    const self = { relay: relay.wsUrl, agentKey: 'ak_1' };

    vi.stubEnv('UNSTUCK_DEVICE_KEY', LINE);
    const byEnv = await new Unstuck(self).remoteBrowser();
    cleanups.push(() => byEnv.close());
    expect(relay.getLastConnectBody()).toMatchObject({ keyed: true, purpose: 'browser' });

    vi.stubEnv('UNSTUCK_DEVICE_KEY', OTHER);
    const byOption = await new Unstuck({ ...self, deviceKey: LINE }).remoteBrowser();
    cleanups.push(() => byOption.close());
    expect(relay.getLastConnectBody()).toMatchObject({ keyed: true });

    const transport = await new EdgeUnstuck({ ...self, deviceKey: LINE }).remoteBrowserTransport();
    expect(relay.getLastConnectBody()).toMatchObject({ keyed: true });
    transport.close();

    await expect(new Unstuck(self).remoteBrowser()).rejects.toMatchObject({ code: 'device_key_not_accepted' });
  });

  it('stays out of the environment of the takeover engine', async () => {
    cleanups.push(async () => void vi.unstubAllEnvs());
    // It names the variables it was started with in the error for a takeover.
    const enginePath = scriptedEngine(
      "out({ id: m.id, error: { code: 'names', message: Object.keys(process.env).filter((k) => k.startsWith('UNSTUCK_')).sort().join() } });",
    );
    const variables = async (deviceKey?: string) => {
      const client = new Unstuck({ relay: 'ws://127.0.0.1:9', agentKey: 'ak_1', enginePath, deviceKey });
      cleanups.push(() => client.close());
      const inner = client as unknown as { ensureEngine(): Promise<{ peer: { request(method: string, params: object): Promise<unknown> } }> };
      return (await inner.ensureEngine()).peer.request('takeover', {}).catch((e: Error) => e.message.split(','));
    };
    expect(await variables()).toContain('UNSTUCK_RELAY_URL');
    expect(await variables(LINE)).not.toContain('UNSTUCK_DEVICE_KEY');
    vi.stubEnv('UNSTUCK_DEVICE_KEY', LINE);
    expect(await variables()).not.toContain('UNSTUCK_DEVICE_KEY');
  });

  it('that is set but empty or broken is an error before any request, without its value', async () => {
    const relay = await relayWithKey();
    const self = { relay: relay.wsUrl, agentKey: 'ak_1' };
    const failure = async (opts: ConstructorParameters<typeof Unstuck>[0]) => {
      const e = await new Unstuck(opts).remoteBrowser().then(() => null, (error: unknown) => error as Error);
      expect(e).toBeInstanceOf(UnstuckConfigError);
      return e!.message;
    };
    const cut = LINE.slice(0, -1);
    expect(await failure({ ...self, deviceKey: '' })).toBe('deviceKey is set but empty');
    expect(await failure({ ...self, deviceKey: cut })).toBe('deviceKey is not a device key');
    await expect(new EdgeUnstuck({ ...self, deviceKey: '' }).remoteBrowserTransport()).rejects.toBeInstanceOf(UnstuckConfigError);
    vi.stubEnv('UNSTUCK_DEVICE_KEY', '');
    expect(await failure(self)).toBe('UNSTUCK_DEVICE_KEY is set but empty');
    vi.stubEnv('UNSTUCK_DEVICE_KEY', cut);
    expect(await failure(self)).toBe('UNSTUCK_DEVICE_KEY is not a device key');
    expect(relay.getRequests()).toBe(0);
  });

  it('never shows when a client is inspected or serialised', async () => {
    cleanups.push(async () => void vi.unstubAllEnvs());
    const self = { relay: 'ws://127.0.0.1:9', agentKey: 'ak_1' };
    const hidden = (client: unknown) => {
      for (const text of [inspect(client, { depth: null, showHidden: false }), JSON.stringify(client)]) {
        expect(text).not.toContain('udk_');
        expect(text).not.toContain(LINE.slice(-20));
      }
    };
    /** With the in-process engine started, so what it holds is looked at too. */
    const started = (inner: unknown) => void (inner as { ensureEngine(): unknown }).ensureEngine();
    const check = (deviceKey?: string) => {
      const binary = new Unstuck({ ...self, deviceKey });
      const inProcess = new Unstuck({ ...self, deviceKey, mode: 'in-process' });
      const edge = new EdgeUnstuck({ ...self, deviceKey });
      started((inProcess as unknown as { inProcess: unknown }).inProcess);
      started((edge as unknown as { inner: unknown }).inner);
      for (const client of [binary, inProcess, edge]) hidden(client);
    };

    check(LINE);
    vi.stubEnv('UNSTUCK_DEVICE_KEY', LINE);
    check();
    hidden(new InProcessUnstuck(self, { UNSTUCK_DEVICE_KEY: LINE }));
    hidden(new InProcessUnstuck({ ...self, deviceKey: LINE }, {}));
  });

  it('survives being hidden twice', () => {
    const twice = hideDeviceKey(hideDeviceKey({ deviceKey: LINE }));
    expect(twice.deviceKey).toBe(LINE);
    expect(Object.keys(twice)).toEqual([]);
  });

  it('goes into the environment the options describe', () => {
    expect(optionEnv({ deviceKey: LINE })).toEqual({ UNSTUCK_DEVICE_KEY: LINE });
    expect(optionEnv({ deviceKey: '' })).toEqual({ UNSTUCK_DEVICE_KEY: '' });
    expect(optionEnv({})).toEqual({});
  });
});
