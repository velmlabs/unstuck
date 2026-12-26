import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { PassThrough } from 'node:stream';
import readline from 'node:readline';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { WebSocket } from 'ws';
import {
  DESKTOP_LIMITS,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  DESKTOP_TOKEN_PREFIX,
  desktopHandshakeInit,
  exportDevicePublicKey,
  parseDesktopPlaintext,
  type DesktopChannel,
} from '@velmlabs/unstuck-protocol';
import { PipeCdp } from '../../src/desktop/pipe-cdp';
import { SEEN_AGENT_KEYS_MAX, hostSocketUrl, runDesktopHost, wrapWebSocket, type DesktopHostDeps, type HostSocket } from '../../src/desktop/host';
import type { SidecarToApp } from '../../src/desktop/app-protocol';
import type { LaunchDesktopChromeOptions, LaunchedDesktopChrome, LaunchOrdinaryChromeOptions, OrdinaryChrome } from '../../src/desktop/chrome';
import type { AttachDesktopGuardOptions, DesktopGuard } from '../../src/desktop/guard';
import { createDesktopProxy, type DesktopProxyOptions } from '../../src/desktop/proxy';

class FakeHostSocket implements HostSocket {
  readonly sentText: any[] = [];
  readonly sentBinary: Uint8Array[] = [];
  closedWith: { code?: number; reason?: string } | null = null;
  private openHandlers: Array<() => void> = [];
  private msgHandlers: Array<(data: string | Uint8Array, isBinary: boolean) => void> = [];
  private closeHandlers: Array<(code: number, reason: string) => void> = [];
  private errHandlers: Array<(err: Error) => void> = [];

  protocol(): string {
    return DESKTOP_SUBPROTOCOL;
  }
  send(data: string | Uint8Array): void {
    if (typeof data === 'string') this.sentText.push(JSON.parse(data));
    else this.sentBinary.push(new Uint8Array(data));
  }
  close(code?: number, reason?: string): void {
    this.closedWith = { code, reason };
  }
  onOpen(h: () => void): void {
    this.openHandlers.push(h);
  }
  onMessage(h: (data: string | Uint8Array, isBinary: boolean) => void): void {
    this.msgHandlers.push(h);
  }
  onClose(h: (code: number, reason: string) => void): void {
    this.closeHandlers.push(h);
  }
  onError(h: (err: Error) => void): void {
    this.errHandlers.push(h);
  }

  emitOpen(): void {
    for (const h of [...this.openHandlers]) h();
  }
  emitText(obj: object): void {
    const raw = JSON.stringify(obj);
    for (const h of [...this.msgHandlers]) h(raw, false);
  }
  emitBinary(chunk: Uint8Array): void {
    for (const h of [...this.msgHandlers]) h(chunk, true);
  }
  emitClose(code: number, reason = ''): void {
    for (const h of [...this.closeHandlers]) h(code, reason);
  }
  emitError(err: Error): void {
    for (const h of [...this.errHandlers]) h(err);
  }
}

function makeFakeChrome(): {
  launched: LaunchedDesktopChrome;
  chromeReceived: any[];
  sendFromChrome: (msg: object) => void;
  closePipe: () => void;
  closeSpy: ReturnType<typeof vi.fn>;
} {
  const toChrome = new PassThrough();
  const fromChrome = new PassThrough();
  const chromeReceived: any[] = [];
  let buf = Buffer.alloc(0);
  toChrome.on('data', (chunk: Buffer) => {
    buf = Buffer.concat([buf, chunk]);
    let idx: number;
    while ((idx = buf.indexOf(0)) !== -1) {
      const frame = buf.subarray(0, idx).toString('utf8');
      buf = buf.subarray(idx + 1);
      if (frame) chromeReceived.push(JSON.parse(frame));
    }
  });
  const cdp = new PipeCdp(toChrome, fromChrome);
  const closeSpy = vi.fn(async () => {
    fromChrome.end();
    toChrome.end();
  });
  return {
    launched: { cdp, pid: 12345, close: closeSpy },
    chromeReceived,
    sendFromChrome: (msg: object) => {
      fromChrome.write(`${JSON.stringify(msg)}\0`);
    },
    closePipe: () => {
      fromChrome.end();
    },
    closeSpy,
  };
}

function makeFakeOrdinary() {
  const handlers: Array<() => void> = [];
  const exit = () => {
    for (const h of handlers.splice(0)) h();
  };
  const closeSpy = vi.fn(async () => exit());
  const chrome: OrdinaryChrome = { pid: 222, onExit: (h) => void handlers.push(h), close: closeSpy };
  return { chrome, exit, closeSpy };
}

async function generateDesktopKeys() {
  const pair = (await crypto.subtle.generateKey(
    { name: 'ECDH', namedCurve: 'P-256' },
    true,
    ['deriveBits'],
  )) as CryptoKeyPair;
  const privateKeyJwk = await crypto.subtle.exportKey('jwk', pair.privateKey);
  const publicKey = await exportDevicePublicKey(pair.publicKey);
  return { privateKeyJwk, publicKey };
}

async function flushMicrotasks(n = 8) {
  for (let i = 0; i < n; i++) await Promise.resolve();
}

describe('hostSocketUrl', () => {
  it('appends /v1/desktop/host and strips trailing slashes while preserving scheme', () => {
    expect(hostSocketUrl('wss://relay.unstuck.sh')).toBe('wss://relay.unstuck.sh/v1/desktop/host');
    expect(hostSocketUrl('wss://relay.unstuck.sh/')).toBe('wss://relay.unstuck.sh/v1/desktop/host');
    expect(hostSocketUrl('ws://127.0.0.1:8787///')).toBe('ws://127.0.0.1:8787/v1/desktop/host');
  });
});

describe('runDesktopHost', () => {
  let root: string;
  let profilesDir: string;
  let downloadsDir: string;
  let desktopKeys: { privateKeyJwk: JsonWebKey; publicKey: string };

  beforeEach(async () => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-host-'));
    profilesDir = path.join(root, 'profiles');
    downloadsDir = path.join(root, 'downloads');
    fs.mkdirSync(downloadsDir, { recursive: true });
    desktopKeys = await generateDesktopKeys();
  });

  afterEach(() => {
    vi.useRealTimers();
    fs.rmSync(root, { recursive: true, force: true });
  });

  function setup(overrides: Partial<DesktopHostDeps> = {}) {
    const stdin = new PassThrough();
    const stdout = new PassThrough();
    let stderrText = '';
    const stderr = { write: (s: string) => ((stderrText += s), true) };
    const out: SidecarToApp[] = [];
    readline.createInterface({ input: stdout }).on('line', (l) => {
      if (l.trim()) out.push(JSON.parse(l));
    });

    const sockets: Array<{ url: string; protocols: string[]; sock: FakeHostSocket }> = [];
    const chromeInstances: Array<ReturnType<typeof makeFakeChrome>> = [];
    const launches: Array<{ mode: 'controlled' | 'ordinary'; restoreTabs?: boolean; headless?: boolean }> = [];
    const ordinary: Array<ReturnType<typeof makeFakeOrdinary>> = [];
    let lastGuardOpts: AttachDesktopGuardOptions | null = null;
    const proxyOpts: DesktopProxyOptions[] = [];
    const guardDone = vi.fn();
    const guardCantSolve = vi.fn();
    const guardDispose = vi.fn();

    const deps: DesktopHostDeps = {
      connectSocket: (url, protocols) => {
        const sock = new FakeHostSocket();
        sockets.push({ url, protocols, sock });
        return sock;
      },
      findBrowser: () => ({ path: '/fake/chrome', kind: 'chrome' }),
      launchOrdinary: async (o: LaunchOrdinaryChromeOptions) => {
        launches.push({ mode: 'ordinary', restoreTabs: o.restoreTabs });
        const c = makeFakeOrdinary();
        ordinary.push(c);
        return c.chrome;
      },
      launchChrome: async (o: LaunchDesktopChromeOptions) => {
        launches.push({ mode: 'controlled', restoreTabs: o.restoreTabs, headless: o.headless });
        const c = makeFakeChrome();
        chromeInstances.push(c);
        return c.launched;
      },
      // The fake Chrome never answers, so the proxy's prepare() (downloads + network guard) is recorded instead.
      createProxy: (opts) => {
        const proxy = createDesktopProxy(opts);
        proxy.prepare = async () => {
          proxyOpts.push(opts);
        };
        return proxy;
      },
      attachGuard: (opts): DesktopGuard => {
        lastGuardOpts = opts;
        return { done: guardDone, cantSolve: guardCantSolve, dispose: guardDispose };
      },
      now: () => 1700000000000,
      ...overrides,
    };

    const done = runDesktopHost({ stdin, stdout, stderr }, deps);
    const sendApp = (msg: object) => {
      stdin.write(JSON.stringify(msg) + '\n');
    };
    const startHost = (extra: Record<string, unknown> = {}) => {
      sendApp({
        t: 'start',
        relayUrl: 'wss://relay.unstuck.sh/',
        desktopToken: 'secret-desktop-token-xyz',
        privateKeyJwk: desktopKeys.privateKeyJwk,
        profilesDir,
        downloadsDir,
        allowPrivate: false,
        askEveryConnect: false,
        allowedKeys: [],
        ...extra,
      });
    };

    return {
      stdin,
      stdout,
      out,
      stderrText: () => stderrText,
      sockets,
      chromeInstances,
      launches,
      ordinary,
      proxyOpts,
      guard: { opts: () => lastGuardOpts, done: guardDone, cantSolve: guardCantSolve, dispose: guardDispose },
      done,
      sendApp,
      startHost,
    };
  }

  it('connects to /v1/desktop/host with subprotocols, emits profiles + ready, and never leaks secrets to stderr/stdout', async () => {
    const h = setup();
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));

    expect(h.sockets[0]!.url).toBe('wss://relay.unstuck.sh/v1/desktop/host');
    expect(h.sockets[0]!.protocols).toEqual([DESKTOP_SUBPROTOCOL_2, DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}secret-desktop-token-xyz`]);

    h.sockets[0]!.sock.emitOpen();
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'status' && m.state === 'ready')).toBe(true));
    expect(h.out.some((m) => m.t === 'profiles' && m.profiles.length === 1 && m.profiles[0]!.name === 'Agent')).toBe(true);

    // Ping -> pong
    h.sockets[0]!.sock.emitText({ t: 'ping' });
    expect(h.sockets[0]!.sock.sentText).toContainEqual({ t: 'pong' });

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);

    // Secrets never appear in stderr or stdout
    const jwkD = desktopKeys.privateKeyJwk.d!;
    expect(h.stderrText()).not.toContain(jwkD);
    expect(h.stderrText()).not.toContain('secret-desktop-token-xyz');
    const stdoutAll = JSON.stringify(h.out);
    expect(stdoutAll).not.toContain(jwkD);
    expect(stdoutAll).not.toContain('secret-desktop-token-xyz');
  });

  it('refuses unknown explicit profile with desktop_denied and detail', async () => {
    const h = setup();
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    h.sockets[0]!.sock.emitOpen();

    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-bad-prof');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-bad-prof',
      keyId: 'key_1111',
      keyName: 'Claude',
      keyHint: 'uk_1111',
      agentPublicKey,
      credential: 'uk_cred',
      profile: 'DoesNotExist',
    });

    await vi.waitFor(() => expect(h.sockets[0]!.sock.sentText).toHaveLength(1));
    expect(h.sockets[0]!.sock.sentText[0]).toEqual({
      t: 'refuse',
      sessionId: 's-bad-prof',
      error: 'desktop_denied',
      detail: 'unknown profile: DoesNotExist',
    });

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('prompts approve_request for unknown key and refuses desktop_not_approved after 120000 ms (fake clock)', async () => {
    vi.useFakeTimers();
    const h = setup();
    h.startHost();
    await flushMicrotasks(20);
    expect(h.sockets).toHaveLength(1);
    h.sockets[0]!.sock.emitOpen();
    await flushMicrotasks(10);

    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-timeout');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-timeout',
      keyId: 'key_unknown',
      keyName: 'Claude',
      keyHint: 'uk_unknown',
      agentPublicKey,
      credential: 'uk_cred',
    });
    await flushMicrotasks(10);

    expect(h.out).toContainEqual({
      t: 'approve_request',
      sessionId: 's-timeout',
      keyId: 'key_unknown',
      keyName: 'Claude',
      keyHint: 'uk_unknown',
      profileId: 'agent',
      profileName: 'Agent',
      keyed: false,
    });

    // A second agent arriving while waiting is refused desktop_busy
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-second',
      keyId: 'key_2',
      keyName: 'Other',
      keyHint: 'uk_2',
      agentPublicKey: (await desktopHandshakeInit(desktopKeys.publicKey, 's-second')).agentPublicKey,
      credential: 'uk_cred2',
    });
    expect(h.sockets[0]!.sock.sentText).toContainEqual({
      t: 'refuse',
      sessionId: 's-second',
      error: 'desktop_busy',
    });

    const closed = { t: 'approval_closed', sessionId: 's-timeout' };
    expect(h.out).not.toContainEqual(closed);
    vi.advanceTimersByTime(DESKTOP_LIMITS.approvalMs);
    await flushMicrotasks(10);
    expect(h.out).toContainEqual(closed);

    expect(h.sockets[0]!.sock.sentText).toContainEqual({
      t: 'refuse',
      sessionId: 's-timeout',
      error: 'desktop_not_approved',
    });

    h.sendApp({ t: 'quit' });
    await flushMicrotasks(10);
    await expect(h.done).resolves.toBe(0);
  });

  it('deny decision refuses with desktop_denied', async () => {
    const h = setup();
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    h.sockets[0]!.sock.emitOpen();

    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-deny');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-deny',
      keyId: 'key_deny',
      keyName: 'Claude',
      keyHint: 'uk_deny',
      agentPublicKey,
      credential: 'uk_cred',
    });

    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'approve_request')).toBe(true));
    h.sendApp({ t: 'approve', sessionId: 's-deny', decision: 'deny' });

    await vi.waitFor(() =>
      expect(h.sockets[0]!.sock.sentText).toContainEqual({
        t: 'refuse',
        sessionId: 's-deny',
        error: 'desktop_denied',
      }),
    );

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('always decision accepts, emits always_allowed, and auto-accepts subsequent connections from that key', async () => {
    const h = setup();
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    h.sockets[0]!.sock.emitOpen();

    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-always-1');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-always-1',
      keyId: 'key_trust',
      keyName: 'Claude',
      keyHint: 'uk_trust',
      agentPublicKey,
      credential: 'uk_cred',
    });

    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'approve_request')).toBe(true));
    h.sendApp({ t: 'approve', sessionId: 's-always-1', decision: 'always' });

    await vi.waitFor(() =>
      expect(h.sockets[0]!.sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-always-1' }),
    );
    expect(h.out).toContainEqual({
      t: 'always_allowed',
      keyId: 'key_trust',
      keyHint: 'uk_trust',
      keyName: 'Claude',
      profileId: 'agent',
      profileName: 'Agent',
    });
    expect(h.out.some((m) => m.t === 'status' && m.state === 'agent')).toBe(true);

    // Agent disconnects -> back to ready
    // Answered in the approval window: every window is told.
    expect(h.out).toContainEqual({ t: 'approval_closed', sessionId: 's-always-1' });
    h.sockets[0]!.sock.emitText({ t: 'agent_gone', sessionId: 's-always-1', reason: 'closed' });
    await vi.waitFor(() =>
      expect(h.out.filter((m) => m.t === 'status').at(-1)).toMatchObject({ t: 'status', state: 'ready' }),
    );

    // Reconnect with same keyHint -> auto-accepted without approve_request
    const approveCountBefore = h.out.filter((m) => m.t === 'approve_request').length;
    const { agentPublicKey: pk2 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-always-2');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-always-2',
      keyId: 'key_trust',
      keyName: 'Claude',
      keyHint: 'uk_trust',
      agentPublicKey: pk2,
      credential: 'uk_cred',
    });

    await vi.waitFor(() =>
      expect(h.sockets[0]!.sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-always-2' }),
    );
    expect(h.out.filter((m) => m.t === 'approve_request').length).toBe(approveCountBefore);
    // Reuses already-running Chrome for that profile
    expect(h.chromeInstances).toHaveLength(1);

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('refuses chrome_missing when no Chrome is installed', async () => {
    const h = setup({ findBrowser: () => null });
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    h.sockets[0]!.sock.emitOpen();

    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-nochrome');
    h.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-nochrome',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey,
      credential: 'uk_cred',
    });

    await vi.waitFor(() =>
      expect(h.sockets[0]!.sock.sentText).toContainEqual({
        t: 'refuse',
        sessionId: 's-nochrome',
        error: 'chrome_missing',
      }),
    );
    expect(h.out).toContainEqual({ t: 'error', error: 'chrome_missing' });

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('stop_agent mid-session answers pending agent command with desktop_stopped and sends end (Review Focus 5)', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();

    const init = await desktopHandshakeInit(desktopKeys.publicKey, 's-stop');
    const { agentPublicKey } = init;
    sock.emitText({
      t: 'agent',
      sessionId: 's-stop',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey,
      credential: 'uk_cred',
    });

    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-stop' }));
    // The desktop's hello is the first binary frame; the agent derives the channel from it.
    expect(sock.sentBinary).toHaveLength(1);
    const channel = await init.finish(sock.sentBinary[0]!);

    // Agent sends an encrypted CDP command that stays pending (Chrome does not reply yet)
    const enc = new TextEncoder();
    const chunks = await channel.seal(enc.encode(JSON.stringify({ k: 'cdp', m: { id: 77, method: 'Runtime.evaluate', params: { expression: '1+1' } } })));
    for (const c of chunks) sock.emitBinary(c);

    await vi.waitFor(() => expect(h.chromeInstances[0]!.chromeReceived.some((m) => m.method === 'Runtime.evaluate')).toBe(true));

    // User clicks Stop Agent
    h.sendApp({ t: 'stop_agent' });

    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({ t: 'end', sessionId: 's-stop', error: 'desktop_stopped' }),
    );
    expect(h.guard.dispose).toHaveBeenCalled();

    // Decrypt binary frames sent back to agent -> must contain error reply for id 77 with desktop_stopped
    const dec = new TextDecoder();
    const decoded: any[] = [];
    for (const bin of sock.sentBinary.slice(1)) {
      const pt = await (channel as DesktopChannel).open(bin);
      if (pt && pt !== 'pending') {
        decoded.push(parseDesktopPlaintext(dec.decode(pt)));
      }
    }
    expect(decoded).toContainEqual({
      k: 'cdp',
      m: { id: 77, error: { code: -32000, message: 'desktop_stopped' } },
    });

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('revoked token (close 4401 or 4403) emits auth_revoked and stops reconnecting (Review Focus 5)', async () => {
    vi.useFakeTimers();
    for (const code of [4401, 4403]) {
      const h = setup();
      h.startHost();
      await flushMicrotasks(20);
      expect(h.sockets).toHaveLength(1);
      h.sockets[0]!.sock.emitClose(code, 'revoked');
      await flushMicrotasks(10);

      expect(h.out).toContainEqual({ t: 'error', error: 'auth_revoked' });

      // Advance well past max backoff — must NOT reconnect
      vi.advanceTimersByTime(120_000);
      await flushMicrotasks(10);
      expect(h.sockets).toHaveLength(1);

      h.sendApp({ t: 'quit' });
      await flushMicrotasks(10);
      await expect(h.done).resolves.toBe(0);
    }
  });

  it('reconnects with exponential backoff (1 s -> 2 s -> ... -> 30 s) on normal disconnect', async () => {
    vi.useFakeTimers();
    const h = setup();
    h.startHost();
    await flushMicrotasks(20);
    expect(h.sockets).toHaveLength(1);

    h.sockets[0]!.sock.emitClose(1006, 'network');
    await flushMicrotasks(5);
    expect(h.out.some((m) => m.t === 'status' && m.state === 'offline')).toBe(true);

    vi.advanceTimersByTime(999);
    await flushMicrotasks(5);
    expect(h.sockets).toHaveLength(1);

    vi.advanceTimersByTime(1);
    await flushMicrotasks(5);
    expect(h.sockets).toHaveLength(2);

    // Second failure -> 2000 ms backoff
    h.sockets[1]!.sock.emitClose(1006, 'network');
    await flushMicrotasks(5);
    vi.advanceTimersByTime(1999);
    expect(h.sockets).toHaveLength(2);
    vi.advanceTimersByTime(1);
    await flushMicrotasks(5);
    expect(h.sockets).toHaveLength(3);

    // Successful open resets backoff to 1000 ms
    h.sockets[2]!.sock.emitOpen();
    await flushMicrotasks(5);
    h.sockets[2]!.sock.emitClose(1006, 'network');
    vi.advanceTimersByTime(1000);
    await flushMicrotasks(5);
    expect(h.sockets).toHaveLength(4);

    h.sendApp({ t: 'quit' });
    await flushMicrotasks(10);
    await expect(h.done).resolves.toBe(0);
  });

  it('handles profile CRUD, open_agent_browser, settings, and needs_you_answer commands', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();

    // Profile create, rename, wipe, delete, list
    h.sendApp({ t: 'profile_create', name: 'Work' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'profiles' && m.profiles.some((p) => p.name === 'Work'))).toBe(true));

    h.sendApp({ t: 'profile_rename', id: 'work', name: 'Office' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'profiles' && m.profiles.some((p) => p.name === 'Office'))).toBe(true));

    h.sendApp({ t: 'profile_wipe', id: 'work' });
    h.sendApp({ t: 'profile_delete', id: 'work' });
    await vi.waitFor(() => expect(h.out.at(-1)).toEqual({ t: 'profiles', profiles: [{ id: 'agent', name: 'Agent', isDefault: true, active: false }] }));

    // Deleting default emits profile_error
    h.sendApp({ t: 'profile_delete', id: 'agent' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'error' && m.error === 'profile_error')).toBe(true));

    // open_agent_browser opens ordinary Chrome for the default profile
    h.sendApp({ t: 'open_agent_browser' });
    await vi.waitFor(() => expect(h.ordinary).toHaveLength(1));
    expect(h.chromeInstances).toHaveLength(0);

    // settings updates askEveryConnect so allowedKeys still prompts
    h.sendApp({ t: 'settings', allowPrivate: true, askEveryConnect: true, allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-ny');
    sock.emitText({
      t: 'agent',
      sessionId: 's-ny',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'approve_request' && m.sessionId === 's-ny')).toBe(true));
    h.sendApp({ t: 'approve', sessionId: 's-ny', decision: 'once' });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-ny' }));

    // Guard triggers needs_you -> app answers done / cant_solve
    h.guard.opts()!.onNeedsYou({ site: 'bank.com', kind: 'challenge', sessionId: 'tk1' });
    await vi.waitFor(() => expect(h.out).toContainEqual({ t: 'needs_you', site: 'bank.com', kind: 'challenge' }));
    expect(h.out.some((m) => m.t === 'status' && m.state === 'needs_you')).toBe(true);

    h.sendApp({ t: 'needs_you_answer', outcome: 'done' });
    await vi.waitFor(() => expect(h.guard.done).toHaveBeenCalledTimes(1));

    h.sendApp({ t: 'needs_you_answer', outcome: 'cant_solve' });
    await vi.waitFor(() => expect(h.guard.cantSolve).toHaveBeenCalledTimes(1));

    h.guard.opts()!.onResolved({ outcome: 'done' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'status' && m.state === 'agent')).toBe(true));

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
    expect(h.chromeInstances[0]!.closeSpy).toHaveBeenCalled();
  });

  it('handles edge cases: invalid JWK, chrome launch error, bad handshake, corrupt binary frame, pipe close, pending stop/gone, profile errors', async () => {
    // 1. Commands before start, blank/invalid stdin lines, and invalid privateKeyJwk
    const badKey = setup();
    badKey.stdin.write('\nnot-json\n');
    badKey.sendApp({ t: 'profile_list' });
    badKey.startHost({ privateKeyJwk: { kty: 'EC', crv: 'P-256' } });
    await vi.waitFor(() =>
      expect(badKey.out).toContainEqual({ t: 'error', error: 'auth_revoked', detail: 'invalid private key' }),
    );
    expect(badKey.sockets).toHaveLength(0);
    // Closing stdin without quit shuts down cleanly
    badKey.stdin.end();
    await expect(badKey.done).resolves.toBe(0);

    // 2. Chrome launch error refuses chrome_missing with detail
    const launchFail = setup({
      launchOrdinary: async () => {
        throw new Error('spawn ENOENT');
      },
      launchChrome: async () => {
        throw new Error('spawn ENOENT');
      },
    });
    launchFail.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }], relayUrl: 'ws://127.0.0.1:9999' });
    await vi.waitFor(() => expect(launchFail.sockets).toHaveLength(1));
    launchFail.sockets[0]!.sock.emitOpen();
    launchFail.sockets[0]!.sock.emitError(new Error('transient'));
    expect(launchFail.stderrText()).toContain('relay socket error');

    const { agentPublicKey: pk1 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-launch-err');
    launchFail.sockets[0]!.sock.emitText({
      t: 'agent',
      sessionId: 's-launch-err',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk1,
      credential: 'uk_cred',
    });
    await vi.waitFor(() =>
      expect(launchFail.sockets[0]!.sock.sentText).toContainEqual({
        t: 'refuse',
        sessionId: 's-launch-err',
        error: 'chrome_missing',
        detail: 'spawn ENOENT',
      }),
    );

    // open_agent_browser with unknown profile & with failing chrome launch
    launchFail.sendApp({ t: 'open_agent_browser', profileId: 'nope' });
    await vi.waitFor(() =>
      expect(launchFail.out).toContainEqual({ t: 'error', error: 'profile_error', detail: 'unknown profile: nope' }),
    );
    launchFail.sendApp({ t: 'open_agent_browser' });
    await vi.waitFor(() =>
      expect(launchFail.out).toContainEqual({ t: 'error', error: 'chrome_missing', detail: 'spawn ENOENT' }),
    );
    launchFail.sendApp({ t: 'quit' });
    await expect(launchFail.done).resolves.toBe(0);

    // 3. Handshake failure, corrupt binary frame, chrome pipe close, guard emitToAgent, pending stop_agent & agent_gone, profile errors
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] }); // duplicate start ignored
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();

    // Ignored inputs: invalid relay text, binary without session, stale approve, needs_you_answer without session
    sock.emitText({ t: 'bogus' });
    sock.emitBinary(new Uint8Array([9, 9, 9]));
    h.sendApp({ t: 'approve', sessionId: 'none', decision: 'once' });
    h.sendApp({ t: 'needs_you_answer', outcome: 'done' });

    // Bad agentPublicKey -> handshake fails -> desktop_denied
    sock.emitText({
      t: 'agent',
      sessionId: 's-bad-hs',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: 'not-a-valid-key',
      credential: 'uk_cred',
    });
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({
        t: 'refuse',
        sessionId: 's-bad-hs',
        error: 'desktop_denied',
        detail: 'handshake failed',
      }),
    );

    // Pending approval interrupted by agent_gone
    const { agentPublicKey: pk2 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-pend-gone');
    sock.emitText({
      t: 'agent',
      sessionId: 's-pend-gone',
      keyId: 'key_new',
      keyName: 'Claude',
      keyHint: 'uk_new',
      agentPublicKey: pk2,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'approve_request' && m.sessionId === 's-pend-gone')).toBe(true));
    sock.emitText({ t: 'agent_gone', sessionId: 's-pend-gone', reason: 'client_left' });
    expect(h.out).toContainEqual({ t: 'approval_closed', sessionId: 's-pend-gone' });

    // Pending approval interrupted by stop_agent
    const { agentPublicKey: pk3 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-pend-stop');
    sock.emitText({
      t: 'agent',
      sessionId: 's-pend-stop',
      keyId: 'key_new',
      keyName: 'Claude',
      keyHint: 'uk_new',
      agentPublicKey: pk3,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'approve_request' && m.sessionId === 's-pend-stop')).toBe(true));
    h.sendApp({ t: 'stop_agent' });
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({ t: 'refuse', sessionId: 's-pend-stop', error: 'desktop_stopped' }),
    );

    // Active session: guard emitToAgent + corrupt binary frame -> ends session
    const init4 = await desktopHandshakeInit(desktopKeys.publicKey, 's-corrupt');
    const pk4 = init4.agentPublicKey;
    const binBefore = sock.sentBinary.length;
    sock.emitText({
      t: 'agent',
      sessionId: 's-corrupt',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk4,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-corrupt' }));

    h.guard.opts()!.emitToAgent({
      name: 'human_check',
      check: { kind: 'challenge', ruleId: 'r1', evidence: [], url: 'https://x.test', site: 'x.test' },
      viewerUrl: 'https://relay.unstuck.sh/v/1',
    });
    await vi.waitFor(() => expect(sock.sentBinary.length).toBeGreaterThan(binBefore + 1));
    const ch4 = await init4.finish(sock.sentBinary[binBefore]!);
    const pt = await ch4.open(sock.sentBinary[binBefore + 1]!);
    expect(pt).not.toBeNull();
    expect(pt).not.toBe('pending');
    expect(parseDesktopPlaintext(new TextDecoder().decode(pt as Uint8Array))).toMatchObject({
      k: 'event',
      name: 'human_check',
    });

    h.guard.opts()!.onResolved({ outcome: 'failed' });
    // Corrupt binary frame tears down session
    sock.emitBinary(new Uint8Array([1, 2, 3]));
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({ t: 'end', sessionId: 's-corrupt', error: 'desktop_stopped' }),
    );

    // Chrome pipe closing mid-session ends session
    const { agentPublicKey: pk5 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-pipe');
    sock.emitText({
      t: 'agent',
      sessionId: 's-pipe',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk5,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-pipe' }));
    h.chromeInstances.at(-1)!.closePipe();
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({ t: 'end', sessionId: 's-pipe', error: 'desktop_stopped' }),
    );

    // Profile list + error branches for create/rename/wipe
    h.sendApp({ t: 'profile_list' });
    h.sendApp({ t: 'profile_create', name: '' });
    h.sendApp({ t: 'profile_rename', id: 'missing', name: 'X' });
    h.sendApp({ t: 'profile_wipe', id: 'missing' });
    await vi.waitFor(() => expect(h.out.filter((m) => m.t === 'error' && m.error === 'profile_error').length).toBeGreaterThanOrEqual(3));

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('wrapWebSocket bridges open, text/binary messages (Buffer, Buffer[], ArrayBuffer), send, close, and error', () => {
    const emitter = new EventEmitter();
    const sent: Array<string | Uint8Array> = [];
    const closed: Array<{ code?: number; reason?: string }> = [];
    const fakeWs = Object.assign(emitter, {
      readyState: WebSocket.CONNECTING as number,
      protocol: '',
      send: (d: string | Uint8Array) => sent.push(d),
      close: (code?: number, reason?: string) => closed.push({ code, reason }),
    });

    const sock = wrapWebSocket(fakeWs);
    const events: any[] = [];
    sock.onOpen(() => events.push({ t: 'open' }));
    sock.onMessage((d, bin) => events.push({ t: 'msg', d, bin }));
    sock.onClose((code, reason) => events.push({ t: 'close', code, reason }));
    sock.onError((err) => events.push({ t: 'error', msg: err.message }));

    // Send ignored while not OPEN
    sock.send('ignored');
    expect(sent).toHaveLength(0);

    fakeWs.readyState = WebSocket.OPEN;
    fakeWs.protocol = DESKTOP_SUBPROTOCOL_2;
    emitter.emit('open');
    expect(sock.protocol()).toBe(DESKTOP_SUBPROTOCOL_2);
    sock.send('hello');
    expect(sent).toEqual(['hello']);

    emitter.emit('message', Buffer.from('{"t":"ping"}'), false);
    emitter.emit('message', Buffer.from([1, 2]), true);
    emitter.emit('message', [Buffer.from([3]), Buffer.from([4])], true);
    emitter.emit('message', new Uint8Array([5, 6]).buffer, true);
    emitter.emit('error', new Error('boom'));
    emitter.emit('error', 'string-err');
    emitter.emit('close', 1000, Buffer.from('bye'));
    sock.close(1000, 'quit');

    expect(events[0]).toEqual({ t: 'open' });
    expect(events[1]).toEqual({ t: 'msg', d: '{"t":"ping"}', bin: false });
    expect(Array.from(events[2].d)).toEqual([1, 2]);
    expect(Array.from(events[3].d)).toEqual([3, 4]);
    expect(Array.from(events[4].d)).toEqual([5, 6]);
    expect(events[5]).toEqual({ t: 'error', msg: 'boom' });
    expect(events[6]).toEqual({ t: 'error', msg: 'string-err' });
    expect(events[7]).toEqual({ t: 'close', code: 1000, reason: 'bye' });
    expect(closed).toEqual([{ code: 1000, reason: 'quit' }]);
  });

  it('refuses concurrent agent with desktop_busy and aborts startSession on stop_agent / agent_gone / reconnect while Chrome is launching', async () => {
    let resolveLaunch!: (c: LaunchedDesktopChrome) => void;
    const h = setup({
      launchChrome: () =>
        new Promise<LaunchedDesktopChrome>((r) => {
          resolveLaunch = r;
        }),
    });
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();

    const { agentPublicKey: pk1 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-start-1');
    const { agentPublicKey: pk2 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-start-2');

    // First agent starts launching Chrome (pending)
    sock.emitText({
      t: 'agent',
      sessionId: 's-start-1',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk1,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(resolveLaunch).toBeDefined());

    // Second concurrent agent while Chrome is still launching -> desktop_busy
    sock.emitText({
      t: 'agent',
      sessionId: 's-start-2',
      keyId: 'key_ok',
      keyName: 'Other',
      keyHint: 'uk_ok',
      agentPublicKey: pk2,
      credential: 'uk_cred',
    });
    expect(sock.sentText).toContainEqual({ t: 'refuse', sessionId: 's-start-2', error: 'desktop_busy' });

    // User triggers stop_agent while Chrome is still launching -> sends end and aborts without accept
    h.sendApp({ t: 'stop_agent' });
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({ t: 'end', sessionId: 's-start-1', error: 'desktop_stopped' }),
    );
    const chrome1 = makeFakeChrome();
    resolveLaunch(chrome1.launched);
    await flushMicrotasks(15);
    expect(sock.sentText.some((m) => m.t === 'accept' && m.sessionId === 's-start-1')).toBe(false);

    // Close chrome1 so the next session launches Chrome again, then cancel via agent_gone
    chrome1.closePipe();
    await flushMicrotasks(10);
    resolveLaunch = undefined as unknown as (c: LaunchedDesktopChrome) => void;

    const { agentPublicKey: pk3 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-start-3');
    sock.emitText({
      t: 'agent',
      sessionId: 's-start-3',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk3,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(resolveLaunch).toBeDefined());

    sock.emitText({ t: 'agent_gone', sessionId: 's-start-3', reason: 'timeout' });
    const chrome2 = makeFakeChrome();
    resolveLaunch(chrome2.launched);
    await flushMicrotasks(15);
    expect(sock.sentText.some((m) => m.t === 'accept' && m.sessionId === 's-start-3')).toBe(false);

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('ignores stale binary decrypt failure after activeSession has been replaced', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();

    const { agentPublicKey: pk1 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-old');
    sock.emitText({
      t: 'agent',
      sessionId: 's-old',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk1,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-old' }));

    // Emit a corrupt binary frame for s-old, then immediately end s-old and start s-new before open() settles
    sock.emitBinary(new Uint8Array([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21]));
    sock.emitText({ t: 'agent_gone', sessionId: 's-old', reason: 'replaced' });

    const { agentPublicKey: pk2 } = await desktopHandshakeInit(desktopKeys.publicKey, 's-new');
    sock.emitText({
      t: 'agent',
      sessionId: 's-new',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: pk2,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-new' }));
    await flushMicrotasks(15);

    // s-new must NOT have been torn down by s-old's stale decrypt failure
    expect(sock.sentText.some((m) => m.t === 'end' && m.sessionId === 's-new')).toBe(false);

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('handles profile_sites and profile_clear_site for idle, running, unknown, and missing-chrome profiles', async () => {
    let storedCookies = [
      { name: 'sid', domain: '.github.com', path: '/' },
      { name: 'tok', domain: 'github.com', path: '/' },
      { name: 'auth', domain: '.linear.app', path: '/' },
    ];
    let browserMissing = false;

    const makeCookieChrome = () => {
      const toChrome = new PassThrough();
      const fromChrome = new PassThrough();
      let buf = Buffer.alloc(0);
      toChrome.on('data', (chunk: Buffer) => {
        buf = Buffer.concat([buf, chunk]);
        let idx: number;
        while ((idx = buf.indexOf(0)) !== -1) {
          const frame = buf.subarray(0, idx).toString('utf8');
          buf = buf.subarray(idx + 1);
          if (!frame) continue;
          const req = JSON.parse(frame);
          if (req.method === 'Storage.getCookies') {
            fromChrome.write(`${JSON.stringify({ id: req.id, result: { cookies: storedCookies } })}\0`);
          } else if (req.method === 'Network.deleteCookies') {
            storedCookies = storedCookies.filter(
              (c) => !(c.name === req.params.name && c.domain === req.params.domain),
            );
            fromChrome.write(`${JSON.stringify({ id: req.id, result: {} })}\0`);
          } else if (req.method === 'Storage.clearDataForOrigin') {
            fromChrome.write(`${JSON.stringify({ id: req.id, result: {} })}\0`);
          }
        }
      });
      const cdp = new PipeCdp(toChrome, fromChrome);
      const closeSpy = vi.fn(async () => {
        fromChrome.end();
        toChrome.end();
      });
      return { launched: { cdp, pid: 7777, close: closeSpy }, closeSpy };
    };

    const launchCalls: Array<{ headless?: boolean }> = [];
    const h = setup({
      findBrowser: () => (browserMissing ? null : { path: '/usr/bin/chrome', kind: 'chrome' }),
      launchChrome: async (opts) => {
        launchCalls.push({ headless: opts.headless });
        return makeCookieChrome().launched;
      },
    });
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));

    // Idle profile: launches headless Chrome, emits profile_sites
    h.sendApp({ t: 'profile_sites', id: 'agent' });
    await vi.waitFor(() =>
      expect(h.out).toContainEqual({
        t: 'profile_sites',
        id: 'agent',
        sites: [
          { domain: 'github.com', cookieCount: 2 },
          { domain: 'linear.app', cookieCount: 1 },
        ],
      }),
    );
    expect(launchCalls[0]).toEqual({ headless: true });

    // Clear one domain on idle profile -> emits updated profile_sites
    h.sendApp({ t: 'profile_clear_site', id: 'agent', domain: 'github.com' });
    await vi.waitFor(() =>
      expect(h.out).toContainEqual({
        t: 'profile_sites',
        id: 'agent',
        sites: [{ domain: 'linear.app', cookieCount: 1 }],
      }),
    );

    // Unknown profile -> profile_error
    h.sendApp({ t: 'profile_sites', id: 'nonexistent' });
    h.sendApp({ t: 'profile_clear_site', id: 'nonexistent', domain: 'linear.app' });
    await vi.waitFor(() =>
      expect(h.out.filter((m) => m.t === 'error' && m.error === 'profile_error').length).toBeGreaterThanOrEqual(2),
    );

    // Missing browser on a new idle profile -> chrome_missing
    h.sendApp({ t: 'profile_create', name: 'Idle' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'profiles' && m.profiles.some((p) => p.id === 'idle'))).toBe(true));
    browserMissing = true;
    h.sendApp({ t: 'profile_sites', id: 'idle' });
    h.sendApp({ t: 'profile_clear_site', id: 'idle', domain: 'example.com' });
    await vi.waitFor(() =>
      expect(h.out.filter((m) => m.t === 'error' && m.error === 'chrome_missing').length).toBeGreaterThanOrEqual(2),
    );

    // Non-chrome_missing error on profile_sites / profile_clear_site -> profile_error
    h.out.length = 0;
    browserMissing = false;
    h.sendApp({ t: 'profile_clear_site', id: 'agent', domain: '...' });
    await vi.waitFor(() =>
      expect(h.out.some((m) => m.t === 'error' && m.error === 'profile_error')).toBe(true),
    );

    // Active agent session reuses proxy.engine()
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    h.sendApp({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    const { agentPublicKey } = await desktopHandshakeInit(desktopKeys.publicKey, 's-cookie');
    sock.emitText({
      t: 'agent',
      sessionId: 's-cookie',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey,
      credential: 'uk_cred',
    });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-cookie' }));
    h.out.length = 0;
    h.sendApp({ t: 'profile_sites', id: 'agent' });
    await vi.waitFor(() =>
      expect(h.out).toContainEqual({
        t: 'profile_sites',
        id: 'agent',
        sites: [{ domain: 'linear.app', cookieCount: 1 }],
      }),
    );
    h.sendApp({ t: 'profile_clear_site', id: 'agent', domain: 'linear.app' });
    await vi.waitFor(() =>
      expect(h.out).toContainEqual({
        t: 'profile_sites',
        id: 'agent',
        sites: [],
      }),
    );

    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  async function connectAgent(
    h: ReturnType<typeof setup>,
    sock: FakeHostSocket,
    sessionId: string,
    extra: Record<string, unknown> = {},
  ) {
    const init = await desktopHandshakeInit(desktopKeys.publicKey, sessionId);
    sock.emitText({
      t: 'agent',
      sessionId,
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: init.agentPublicKey,
      credential: 'uk_cred',
      ...extra,
    });
    return init;
  }

  describe('ordinary Chrome while no agent is connected', () => {
    async function ready(overrides: Partial<DesktopHostDeps> = {}) {
      const h = setup(overrides);
      h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
      await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
      const sock = h.sockets[0]!.sock;
      sock.emitOpen();
      return { h, sock };
    }
    const quit = async (h: ReturnType<typeof setup>) => {
      h.sendApp({ t: 'quit' });
      await expect(h.done).resolves.toBe(0);
    };
    const lastProfiles = (h: ReturnType<typeof setup>) => h.out.filter((m) => m.t === 'profiles').at(-1);

    it('restarts it under control, with its tabs, when an agent connects', async () => {
      const { h, sock } = await ready();
      h.sendApp({ t: 'open_agent_browser' });
      await vi.waitFor(() => expect(h.ordinary).toHaveLength(1));
      await vi.waitFor(() => expect(lastProfiles(h)).toMatchObject({ profiles: [{ id: 'agent', active: true }] }));

      await connectAgent(h, sock, 's-1');
      await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-1' }));
      expect(h.ordinary[0]!.closeSpy).toHaveBeenCalled();
      expect(h.launches).toEqual([
        { mode: 'ordinary', restoreTabs: false },
        { mode: 'controlled', restoreTabs: true, headless: undefined },
      ]);
      expect(h.out).toContainEqual({ t: 'activity', at: 1700000000000, text: 'Restarted the Agent browser so an agent that calls itself “Claude” can use it' });
      expect(h.out).toContainEqual({ t: 'activity', at: 1700000000000, text: 'An agent that calls itself “Claude” connected (Agent)' });
      await quit(h);
    });

    it('leaves the browser alone while an agent uses it, and opens it as ordinary Chrome afterwards', async () => {
      const { h, sock } = await ready();
      await connectAgent(h, sock, 's-1');
      await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-1' }));
      expect(h.launches).toEqual([{ mode: 'controlled', restoreTabs: false, headless: undefined }]);

      h.sendApp({ t: 'open_agent_browser' });
      // Stop overtakes what waits, so first see that the click was handled.
      const before = h.out.length;
      h.sendApp({ t: 'profile_list' });
      await vi.waitFor(() => expect(h.out.slice(before)).toContainEqual(expect.objectContaining({ t: 'profiles' })));
      h.sendApp({ t: 'stop_agent' });
      await vi.waitFor(() => expect(h.out).toContainEqual({ t: 'activity', at: 1700000000000, text: 'Agent stopped' }));
      expect(h.launches).toHaveLength(1);
      expect(h.chromeInstances[0]!.closeSpy).not.toHaveBeenCalled();

      h.sendApp({ t: 'open_agent_browser' });
      await vi.waitFor(() => expect(h.ordinary).toHaveLength(1));
      expect(h.chromeInstances[0]!.closeSpy).toHaveBeenCalled();
      expect(h.launches[1]).toEqual({ mode: 'ordinary', restoreTabs: true });
      await quit(h);
      expect(h.ordinary[0]!.closeSpy).toHaveBeenCalled();
    });

    it('brings up the open window on a second click, and forgets it once the person closes it', async () => {
      const { h, sock } = await ready();
      h.sendApp({ t: 'open_agent_browser' });
      h.sendApp({ t: 'open_agent_browser' });
      await vi.waitFor(() => expect(h.ordinary).toHaveLength(2));
      expect(h.launches.map((l) => l.restoreTabs)).toEqual([false, false]);
      h.ordinary[1]!.exit(); // the second Chrome hands over to the first and exits
      h.sendApp({ t: 'profile_list' });
      await vi.waitFor(() => expect(lastProfiles(h)).toMatchObject({ profiles: [{ active: true }] }));

      h.ordinary[0]!.exit();
      await vi.waitFor(() => expect(lastProfiles(h)).toMatchObject({ profiles: [{ active: false }] }));
      await connectAgent(h, sock, 's-1');
      await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-1' }));
      expect(h.launches.at(-1)).toMatchObject({ mode: 'controlled', restoreTabs: false });
      await quit(h);
    });

    it('closes a browser that finishes starting while the app quits', async () => {
      let finish!: () => void;
      const fake = makeFakeOrdinary();
      const launching = vi.fn(() => new Promise<OrdinaryChrome>((r) => (finish = () => r(fake.chrome))));
      const { h } = await ready({ launchOrdinary: launching });
      h.sendApp({ t: 'open_agent_browser' });
      await vi.waitFor(() => expect(launching).toHaveBeenCalled());
      h.stdin.end();
      finish();
      await expect(h.done).resolves.toBe(0);
      expect(fake.closeSpy).toHaveBeenCalled();
    });

    it('closes it for a moment to list the sites, then opens it again', async () => {
      const { h } = await ready({
        launchChrome: async () => {
          const c = makeFakeChrome();
          const send = c.launched.cdp.send.bind(c.launched.cdp);
          c.launched.cdp.send = (m: any) => {
            send(m);
            setTimeout(() => c.sendFromChrome({ id: m.id, result: { cookies: [{ name: 'a', domain: 'x.com' }] } }), 0);
          };
          return c.launched;
        },
      });
      h.sendApp({ t: 'open_agent_browser' });
      h.sendApp({ t: 'profile_sites', id: 'agent' });
      await vi.waitFor(() =>
        expect(h.out).toContainEqual({ t: 'profile_sites', id: 'agent', sites: [{ domain: 'x.com', cookieCount: 1 }] }),
      );
      await vi.waitFor(() => expect(h.ordinary).toHaveLength(2));
      expect(h.ordinary[0]!.closeSpy).toHaveBeenCalled();
      expect(h.launches.at(-1)).toEqual({ mode: 'ordinary', restoreTabs: true });
      await quit(h);
    });
  });

  it('refuses a replayed agent frame (an agent public key it has already seen), even after the session ended', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    const init = await connectAgent(h, sock, 's-orig');
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-orig' }));
    sock.emitText({ t: 'agent_gone', sessionId: 's-orig', reason: 'closed' });
    await vi.waitFor(() => expect(h.out.filter((m) => m.t === 'status').at(-1)).toMatchObject({ state: 'ready' }));

    sock.emitText({
      t: 'agent',
      sessionId: 's-replay',
      keyId: 'key_ok',
      keyName: 'Claude',
      keyHint: 'uk_ok',
      agentPublicKey: init.agentPublicKey,
      credential: 'uk_cred',
    });
    expect(sock.sentText).toContainEqual({
      t: 'refuse',
      sessionId: 's-replay',
      error: 'desktop_denied',
      detail: 'agent key already used',
    });
    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('forgets the oldest seen agent keys past SEEN_AGENT_KEYS_MAX', async () => {
    const h = setup();
    h.startHost();
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    const agent = (i: number) => ({
      t: 'agent',
      sessionId: `s-${i}`,
      keyId: 'key_x',
      keyName: 'X',
      keyHint: 'uk_x',
      agentPublicKey: `pk-${i}`,
      credential: 'c',
      profile: 'NoSuchProfile',
    });
    for (let i = 0; i <= SEEN_AGENT_KEYS_MAX; i++) sock.emitText(agent(i));
    sock.emitText(agent(0));
    expect(sock.sentText.at(-1)).toMatchObject({ sessionId: 's-0', detail: 'unknown profile: NoSuchProfile' });
    // Re-adding key 0 pushed out key 1; key 2 is still remembered.
    sock.emitText(agent(2));
    expect(sock.sentText.at(-1)).toMatchObject({ sessionId: 's-2', detail: 'agent key already used' });
    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('auto-accepts only an allowed { keyId, profileId } pair, never by key hint alone', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'work' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    h.sendApp({ t: 'profile_create', name: 'Work' });
    await vi.waitFor(() => expect(h.out.some((m) => m.t === 'profiles' && m.profiles.some((p) => p.id === 'work'))).toBe(true));

    // Same key, other profile: prompts.
    await connectAgent(h, sock, 's-agent-profile');
    await vi.waitFor(() =>
      expect(h.out).toContainEqual(expect.objectContaining({ t: 'approve_request', sessionId: 's-agent-profile', profileId: 'agent' })),
    );
    h.sendApp({ t: 'approve', sessionId: 's-agent-profile', decision: 'deny' });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'refuse', sessionId: 's-agent-profile', error: 'desktop_denied' }));

    // Another key with the same hint, allowed profile: prompts.
    await connectAgent(h, sock, 's-same-hint', { keyId: 'key_other', profile: 'Work' });
    await vi.waitFor(() => expect(h.out).toContainEqual(expect.objectContaining({ t: 'approve_request', sessionId: 's-same-hint' })));
    h.sendApp({ t: 'approve', sessionId: 's-same-hint', decision: 'deny' });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'refuse', sessionId: 's-same-hint', error: 'desktop_denied' }));

    // The allowed pair connects without a prompt.
    await connectAgent(h, sock, 's-pair', { profile: 'Work' });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-pair' }));
    expect(h.out.some((m) => m.t === 'approve_request' && m.sessionId === 's-pair')).toBe(false);
    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('prepares the proxy (downloads, network guard) before accepting, sends the hello first, and reads allowPrivate live', async () => {
    const h = setup();
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    const init = await connectAgent(h, sock, 's-prep');
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'accept', sessionId: 's-prep' }));
    expect(h.proxyOpts).toHaveLength(1);
    expect(h.proxyOpts[0]!.downloadsDir).toBe(downloadsDir);
    const allow = h.proxyOpts[0]!.allowPrivate as () => boolean;
    expect(allow()).toBe(false);
    h.sendApp({ t: 'settings', allowPrivate: true, askEveryConnect: false, allowedKeys: [] });
    await vi.waitFor(() => expect(allow()).toBe(true));

    // First binary frame is the hello; the agent's channel works with it.
    const channel = await init.finish(sock.sentBinary[0]!);
    h.guard.opts()!.emitToAgent({
      name: 'human_check',
      check: { kind: 'challenge', ruleId: 'r1', evidence: [], url: 'https://x.test', site: 'x.test' },
    });
    await vi.waitFor(() => expect(sock.sentBinary.length).toBe(2));
    expect(await channel.open(sock.sentBinary[1]!)).toBeInstanceOf(Uint8Array);
    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });

  it('refuses the agent when preparing the browser fails, and drops a session stopped while preparing', async () => {
    let fail = true;
    let release!: () => void;
    const closed: string[] = [];
    const h = setup({
      createProxy: (opts) => {
        const proxy = createDesktopProxy(opts);
        const close = proxy.close;
        proxy.close = (r) => {
          closed.push(r);
          close(r);
        };
        proxy.prepare = () => (fail ? Promise.reject(new Error('no browser target')) : new Promise<void>((r) => (release = r)));
        return proxy;
      },
    });
    h.startHost({ allowedKeys: [{ keyId: 'key_ok', profileId: 'agent' }] });
    await vi.waitFor(() => expect(h.sockets).toHaveLength(1));
    const sock = h.sockets[0]!.sock;
    sock.emitOpen();
    await connectAgent(h, sock, 's-fail');
    await vi.waitFor(() =>
      expect(sock.sentText).toContainEqual({
        t: 'refuse',
        sessionId: 's-fail',
        error: 'desktop_denied',
        detail: 'browser setup failed: no browser target',
      }),
    );
    expect(closed).toEqual(['desktop_stopped']);

    fail = false;
    await connectAgent(h, sock, 's-slow');
    await vi.waitFor(() => expect(release).toBeTypeOf('function'));
    h.sendApp({ t: 'stop_agent' });
    await vi.waitFor(() => expect(sock.sentText).toContainEqual({ t: 'end', sessionId: 's-slow', error: 'desktop_stopped' }));
    release();
    await vi.waitFor(() => expect(closed).toEqual(['desktop_stopped', 'desktop_stopped']));
    expect(sock.sentText).not.toContainEqual({ t: 'accept', sessionId: 's-slow' });

    // A failure after the session was stopped refuses nothing more.
    fail = true;
    const before = sock.sentText.length;
    sock.emitClose(1006);
    await flushMicrotasks(20);
    expect(sock.sentText.length).toBe(before);
    h.sendApp({ t: 'quit' });
    await expect(h.done).resolves.toBe(0);
  });
});
