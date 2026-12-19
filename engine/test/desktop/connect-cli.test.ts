import { EventEmitter } from 'node:events';
import http from 'node:http';
import { PassThrough } from 'node:stream';
import { afterEach, describe, expect, it } from 'vitest';
import WebSocket, { WebSocketServer } from 'ws';
import {
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  desktopHandshakeAccept,
  exportDevicePublicKey,
  newDeviceKeyPair,
  parseDesktopPlaintext,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type HumanCheck,
} from '@velmlabs/unstuck-protocol';
import { main } from '../../src/cli';
import { runDesktopCli } from '../../src/desktop/connect-cli';
import { startLocalDesktopServer } from '../../src/desktop/server';

const enc = new TextEncoder();
const dec = new TextDecoder();

interface FakeRelayOptions {
  cloud?: boolean;
  desktops?: { id: string; name: string; online: boolean }[];
  refuse?: { error: DesktopError; detail?: string };
}

async function startFakeRelay(opts: FakeRelayOptions = {}) {
  const desktopKeys = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(desktopKeys.publicKey);
  const desktops = opts.desktops ?? [{ id: 'dsk_mac', name: 'Work Mac', online: true }];
  const prefix = opts.cloud ? '/api/v1/desktops' : '/v1/desktops';

  let lastConnectBody: Record<string, unknown> | null = null;
  let lastAuthHeader: string | null = null;
  let hostChannel: DesktopChannel | null = null;
  let agentWs: WebSocket | null = null;
  let hostHello: Uint8Array | null = null;

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    lastAuthHeader = req.headers.authorization ?? null;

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
      const sessionId = 'ds_cli_1';
      const secret = 'secret_cli_1';
      ({ channel: hostChannel, hello: hostHello } = await desktopHandshakeAccept(
        desktopKeys.privateKey,
        String(lastConnectBody!.agentPublicKey),
        sessionId,
      ));
      const addr = server.address() as { port: number };
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(
        JSON.stringify({
          relayUrl: `ws://127.0.0.1:${addr.port}`,
          sessionId,
          secret,
          desktopPublicKey,
        }),
      );
      return;
    }

    res.writeHead(404);
    res.end();
  });

  const wss = new WebSocketServer({
    noServer: true,
    handleProtocols: (protocols) => (protocols.has(DESKTOP_SUBPROTOCOL) ? DESKTOP_SUBPROTOCOL : false),
  });

  server.on('upgrade', (req, socket, head) => {
    const protocols = (req.headers['sec-websocket-protocol'] ?? '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    if (!protocols.includes(DESKTOP_SUBPROTOCOL) || !protocols.includes(`${DESKTOP_SECRET_PREFIX}secret_cli_1`)) {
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
      ws.send(hostHello!);
      ws.on('message', async (raw, isBinary) => {
        if (!isBinary || !hostChannel) return;
        const bytes = raw instanceof Buffer ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength) : new Uint8Array(raw as ArrayBuffer);
        const opened = await hostChannel.open(bytes);
        if (!opened || opened === 'pending') return;
        const plain = parseDesktopPlaintext(dec.decode(opened));
        if (plain?.k === 'cdp') {
          const msg = plain.m as { id?: number; method?: string };
          const reply: DesktopPlaintext = {
            k: 'cdp',
            m: { id: msg.id, result: { echoed: msg.method } },
          };
          const chunks = await hostChannel.seal(enc.encode(JSON.stringify(reply)));
          for (const c of chunks) ws.send(c);
        }
      });
    });
  });

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const addr = server.address() as { port: number };
  const httpBase = `http://127.0.0.1:${addr.port}`;
  const wsBase = `ws://127.0.0.1:${addr.port}`;

  return {
    httpBase,
    wsBase,
    get lastConnectBody() {
      return lastConnectBody;
    },
    get lastAuthHeader() {
      return lastAuthHeader;
    },
    async emitHumanCheck(check: HumanCheck, viewerUrl?: string) {
      if (!hostChannel || !agentWs) throw new Error('not connected');
      const payload: DesktopPlaintext = { k: 'event', name: 'human_check', check, ...(viewerUrl ? { viewerUrl } : {}) };
      const chunks = await hostChannel.seal(enc.encode(JSON.stringify(payload)));
      for (const c of chunks) agentWs.send(c);
    },
    endSession(error: DesktopError, detail?: string) {
      if (!agentWs) throw new Error('not connected');
      agentWs.send(JSON.stringify({ t: 'closed', error, ...(detail ? { detail } : {}) }));
      agentWs.close(1000, error);
    },
    async close() {
      agentWs?.terminate();
      await new Promise<void>((r) => wss.close(() => r()));
      await new Promise<void>((r) => server.close(() => r()));
    },
  };
}

function makeIO(env: Record<string, string | undefined> = {}) {
  const stdin = new PassThrough();
  const stdoutChunks: string[] = [];
  const stderrChunks: string[] = [];
  const signals = new EventEmitter();
  const stdoutWaiters: Array<() => void> = [];
  const stderrWaiters: Array<() => void> = [];

  const stdout = new PassThrough();
  stdout.on('data', (d) => {
    stdoutChunks.push(d.toString('utf8'));
    for (const w of stdoutWaiters.splice(0)) w();
  });

  const stderr = {
    write(s: string) {
      stderrChunks.push(s);
      for (const w of stderrWaiters.splice(0)) w();
      return true;
    },
  };

  return {
    io: { stdin, stdout, stderr, env, assets: {}, signals },
    signals,
    get stdout() {
      return stdoutChunks.join('');
    },
    get stderr() {
      return stderrChunks.join('');
    },
    async waitForStdout(predicate: (s: string) => boolean, timeoutMs = 3000) {
      const deadline = Date.now() + timeoutMs;
      while (!predicate(stdoutChunks.join(''))) {
        const remaining = deadline - Date.now();
        if (remaining <= 0) throw new Error(`Timed out waiting for stdout. Got: ${stdoutChunks.join('')}`);
        await Promise.race([
          new Promise<void>((r) => stdoutWaiters.push(r)),
          new Promise<void>((r) => setTimeout(r, remaining)),
        ]);
      }
      return stdoutChunks.join('');
    },
    async waitForStderr(predicate: (s: string) => boolean, timeoutMs = 3000) {
      const deadline = Date.now() + timeoutMs;
      while (!predicate(stderrChunks.join(''))) {
        const remaining = deadline - Date.now();
        if (remaining <= 0) throw new Error(`Timed out waiting for stderr. Got: ${stderrChunks.join('')}`);
        await Promise.race([
          new Promise<void>((r) => stderrWaiters.push(r)),
          new Promise<void>((r) => setTimeout(r, remaining)),
        ]);
      }
      return stderrChunks.join('');
    },
  };
}

describe('unstuck desktop connect CLI', () => {
  const cleanups: Array<() => Promise<void>> = [];

  afterEach(async () => {
    while (cleanups.length) {
      await cleanups.pop()!();
    }
  });

  it('prints ws endpoint, proxies CDP, logs human_check to stderr, and exits 3 with desktop_stopped when host ends', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const harness = makeIO({
      UNSTUCK_RELAY_URL: relay.wsBase,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });

    const exitPromise = main(['desktop', 'connect'], harness.io);

    const out = await harness.waitForStdout((s) => s.includes('\n'));
    const wsEndpoint = out.trim();
    expect(wsEndpoint).toMatch(/^ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[A-Za-z0-9_-]{22}$/);

    // Verify CDP round-trip through local server
    const ws = new WebSocket(wsEndpoint);
    await new Promise<void>((res, rej) => {
      ws.once('open', res);
      ws.once('error', rej);
    });
    const replyP = new Promise<string>((res) => ws.once('message', (d) => res(d.toString())));
    ws.send(JSON.stringify({ id: 7, method: 'Browser.getVersion' }));
    expect(JSON.parse(await replyP)).toEqual({ id: 7, result: { echoed: 'Browser.getVersion' } });

    // Emit human_check with and without viewerUrl
    await relay.emitHumanCheck(
      { kind: 'challenge', ruleId: 'cf', evidence: [], url: 'https://shop.example/cart', site: 'shop.example' },
      'https://viewer.unstuck.sh/s/1',
    );
    await harness.waitForStderr((s) => s.includes('https://viewer.unstuck.sh/s/1'));
    expect(harness.stderr).toContain('[unstuck] person needed: challenge on shop.example https://viewer.unstuck.sh/s/1\n');

    await relay.emitHumanCheck({ kind: 'login', ruleId: 'auth', evidence: [], url: 'https://bank.example/in', site: 'bank.example' });
    await harness.waitForStderr((s) => s.includes('login on bank.example'));
    expect(harness.stderr).toContain('[unstuck] person needed: login on bank.example\n');

    // Host ends session -> exit 3 with desktop_stopped on stderr
    relay.endSession('desktop_stopped');
    const code = await exitPromise;
    expect(code).toBe(3);
    expect(harness.stderr).toContain('desktop_stopped');
    ws.terminate();
  });

  it('honors --port 9222, --desktop, --profile, and --json output with Cloud API key', async () => {
    const relay = await startFakeRelay({
      cloud: true,
      desktops: [
        { id: 'dsk_1', name: 'Home PC', online: true },
        { id: 'dsk_2', name: 'Work Mac', online: true },
      ],
    });
    cleanups.push(() => relay.close());

    const harness = makeIO({
      UNSTUCK_API_KEY: 'usk_cloud_key',
      UNSTUCK_CLOUD_API: relay.httpBase,
    });

    const exitPromise = main(
      ['desktop', 'connect', '--desktop', 'Work Mac', '--profile', 'work', '--port', '9222', '--json'],
      harness.io,
    );

    const out = await harness.waitForStdout((s) => s.includes('\n'));
    const parsed = JSON.parse(out.trim()) as { wsEndpoint: string; desktop: { id: string; name: string } };
    expect(parsed.wsEndpoint).toMatch(/^ws:\/\/127\.0\.0\.1:9222\/devtools\/browser\/[A-Za-z0-9_-]{22}$/);
    expect(parsed.desktop).toEqual({ id: 'dsk_2', name: 'Work Mac' });
    expect(relay.lastConnectBody?.profile).toBe('work');
    expect(relay.lastAuthHeader).toBe('Bearer usk_cloud_key');

    // Signal shuts down cleanly with exit code 0
    harness.signals.emit('SIGINT');
    expect(await exitPromise).toBe(0);
  });

  it('exits 3 with error code on stderr when connect fails (refused or desktop_required)', async () => {
    const relay = await startFakeRelay({
      desktops: [
        { id: 'dsk_1', name: 'Home PC', online: true },
        { id: 'dsk_2', name: 'Work Mac', online: true },
      ],
    });
    cleanups.push(() => relay.close());

    const harness = makeIO({
      UNSTUCK_RELAY_URL: relay.wsBase,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });

    const code = await runDesktopCli(['connect'], harness.io, harness.io.env);
    expect(code).toBe(3);
    expect(harness.stderr.trim()).toBe('desktop_required');

    const refusedRelay = await startFakeRelay({ refuse: { error: 'desktop_busy', detail: 'other-agent' } });
    cleanups.push(() => refusedRelay.close());
    const harness2 = makeIO({
      UNSTUCK_RELAY_URL: refusedRelay.wsBase,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });
    const code2 = await runDesktopCli(['connect'], harness2.io, harness2.io.env);
    expect(code2).toBe(3);
    expect(harness2.stderr.trim()).toBe('desktop_busy');
  });

  it('handles usage errors (missing subcommand, bad flags, bad port, missing credentials) and --help', async () => {
    const hHelp = makeIO();
    expect(await runDesktopCli(['--help'], hHelp.io, hHelp.io.env)).toBe(0);
    expect(hHelp.stdout).toContain('desktop connect');

    const hConnectHelp = makeIO();
    expect(await runDesktopCli(['connect', '--help'], hConnectHelp.io, hConnectHelp.io.env)).toBe(0);
    expect(hConnectHelp.stdout).toContain('desktop connect');

    const hMissingSub = makeIO();
    expect(await runDesktopCli([], hMissingSub.io, hMissingSub.io.env)).toBe(2);
    expect(hMissingSub.stderr).toContain('desktop connect');

    const hBadFlag = makeIO({ UNSTUCK_API_KEY: 'k' });
    expect(await runDesktopCli(['connect', '--nope'], hBadFlag.io, hBadFlag.io.env)).toBe(2);

    const hBadPort = makeIO({ UNSTUCK_API_KEY: 'k' });
    expect(await runDesktopCli(['connect', '--port', 'notanumber'], hBadPort.io, hBadPort.io.env)).toBe(2);

    const hOutOfRangePort = makeIO({ UNSTUCK_API_KEY: 'k' });
    expect(await runDesktopCli(['connect', '--port', '70000'], hOutOfRangePort.io, hOutOfRangePort.io.env)).toBe(2);

    const hNoCreds = makeIO({});
    expect(await runDesktopCli(['connect'], hNoCreds.io, hNoCreds.io.env)).toBe(2);
    expect(hNoCreds.stderr).toContain('UNSTUCK_API_KEY');

    const hRelayNoKey = makeIO({ UNSTUCK_RELAY_URL: 'ws://127.0.0.1:9999' });
    expect(await runDesktopCli(['connect'], hRelayNoKey.io, hRelayNoKey.io.env)).toBe(2);
    expect(hRelayNoKey.stderr).toContain('UNSTUCK_AGENT_KEY');

    const hExtraPos = makeIO({ UNSTUCK_API_KEY: 'k' });
    expect(await runDesktopCli(['connect', 'extra'], hExtraPos.io, hExtraPos.io.env)).toBe(2);
    expect(hExtraPos.stderr).toContain('unexpected argument');
  });

  it('exits 3 on non-DesktopBridgeError connect failure and on EADDRINUSE port conflict', async () => {
    // 1. Non-DesktopBridgeError (HTTP 500 from API)
    const errServer = http.createServer((_req, res) => {
      res.writeHead(500, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ message: 'internal boom' }));
    });
    await new Promise<void>((r) => errServer.listen(0, '127.0.0.1', r));
    cleanups.push(() => new Promise<void>((r) => errServer.close(() => r())));
    const errPort = (errServer.address() as { port: number }).port;

    const hErr = makeIO({
      UNSTUCK_RELAY_URL: `ws://127.0.0.1:${errPort}`,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });
    expect(await runDesktopCli(['connect'], hErr.io, hErr.io.env)).toBe(3);
    expect(hErr.stderr).toContain('internal boom');

    // 2. Port already in use (EADDRINUSE) closes bridge and exits 3
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());
    const blocker = http.createServer();
    await new Promise<void>((r) => blocker.listen(0, '127.0.0.1', r));
    cleanups.push(() => new Promise<void>((r) => blocker.close(() => r())));
    const busyPort = (blocker.address() as { port: number }).port;

    const hBusy = makeIO({
      UNSTUCK_RELAY_URL: relay.wsBase,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });
    expect(await runDesktopCli(['connect', '--port', String(busyPort)], hBusy.io, hBusy.io.env)).toBe(3);
    expect(hBusy.stderr).toMatch(/EADDRINUSE|address already in use/i);
  });

  it('exits 3 with error code without hanging if bridge closes before startLocalDesktopServer resolves', async () => {
    const relay = await startFakeRelay();
    cleanups.push(() => relay.close());

    const harness = makeIO({
      UNSTUCK_RELAY_URL: relay.wsBase,
      UNSTUCK_AGENT_KEY: 'ak_test',
    });

    const code = await runDesktopCli(['connect'], harness.io, harness.io.env, {
      startServer: async (bridge, opts) => {
        // Simulate remote desktop ending session while local server is binding
        relay.endSession('desktop_stopped');
        await new Promise((r) => setTimeout(r, 30));
        return startLocalDesktopServer(bridge, opts);
      },
    });

    expect(code).toBe(3);
    expect(harness.stdout).toBe('');
    expect(harness.stderr.trim()).toBe('desktop_stopped');
  });
});
