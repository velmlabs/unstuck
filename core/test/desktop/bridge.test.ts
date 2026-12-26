import { describe, expect, it, vi } from 'vitest';
import {
  DESKTOP_CHUNK_BYTES,
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  desktopHandshakeAccept,
  exportDevicePublicKey,
  newDeviceKeyPair,
  parseDesktopPlaintext,
  type DesktopChannel,
  type DesktopPlaintext,
  type HumanCheck,
} from '@velmlabs/unstuck-protocol';
import {
  DesktopBridgeError,
  connectDesktopBridge,
  formatDesktopError,
  selectDesktop,
  type DesktopInfo,
} from '../../src/desktop/bridge';

const enc = new TextEncoder();
const dec = new TextDecoder();

class FakeSocket {
  static OPEN = 1;
  static CLOSED = 3;
  readyState = 0;
  binaryType = 'blob';
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: ((ev: { code: number; reason: string }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  readonly sent: (string | Uint8Array)[] = [];
  closeCalls: { code?: number; reason?: string }[] = [];

  constructor(
    readonly url: string,
    readonly protocols?: string | string[],
    private readonly onSend?: (sock: FakeSocket, data: string | Uint8Array) => void,
  ) {}

  open(): void {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.({});
  }

  serverSend(data: string | Uint8Array): void {
    if (this.readyState !== FakeSocket.OPEN) return;
    const payload =
      typeof data === 'string'
        ? data
        : data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
    this.onmessage?.({ data: payload });
  }

  serverClose(code = 1000, reason = ''): void {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code, reason });
  }

  send(data: string | Uint8Array): void {
    this.sent.push(data);
    this.onSend?.(this, data);
  }

  close(code?: number, reason?: string): void {
    this.closeCalls.push({ code, reason });
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code: code ?? 1000, reason: reason ?? '' });
  }
}

async function setupHarness(opts?: {
  desktops?: DesktopInfo[];
  refuse?: { error: string; detail?: string };
  hello?: 'after_ready' | 'before_ready' | 'bad' | 'none';
  onHostCdp?: (msg: Record<string, unknown>, sendPlain: (p: DesktopPlaintext) => Promise<void>) => Promise<void> | void;
}) {
  const desktopKeys = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(desktopKeys.publicKey);
  const desktops = opts?.desktops ?? [{ id: 'dsk_1', name: 'Work Mac', online: true }];
  const sessionId = 'ds_test_1';
  const secret = 'sec_test_123';
  const requests: { url: string; init?: RequestInit; body?: unknown }[] = [];
  let hostChannel: DesktopChannel | null = null;
  let hostHello: Uint8Array | null = null;
  let activeSocket: FakeSocket | null = null;

  const sendPlain = async (p: DesktopPlaintext) => {
    if (!hostChannel || !activeSocket) return;
    const chunks = await hostChannel.seal(enc.encode(JSON.stringify(p)));
    for (const c of chunks) activeSocket.serverSend(c);
  };

  const fakeFetch: typeof fetch = async (input, init) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    const body = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined;
    requests.push({ url, init, body });

    if (url.endsWith('/desktops')) {
      return new Response(JSON.stringify(desktops), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }
    if (url.endsWith('/connect')) {
      const accepted = await desktopHandshakeAccept(desktopKeys.privateKey, body.agentPublicKey, sessionId);
      hostChannel = accepted.channel;
      hostHello = accepted.hello;
      return new Response(
        JSON.stringify({
          relayUrl: 'wss://relay.example.test',
          sessionId,
          secret,
          desktopPublicKey,
        }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      );
    }
    return new Response(JSON.stringify({ error: 'not_found' }), { status: 404 });
  };

  class MockWebSocket extends FakeSocket {
    constructor(url: string, protocols?: string | string[]) {
      super(url, protocols, async (_sock, data) => {
        if (typeof data === 'string' || !hostChannel) return;
        const opened = await hostChannel.open(data);
        if (opened === 'pending' || opened === null) return;
        const plain = parseDesktopPlaintext(dec.decode(opened));
        if (plain?.k === 'cdp') {
          await opts?.onHostCdp?.(plain.m as Record<string, unknown>, sendPlain);
        }
      });
      activeSocket = this;
      queueMicrotask(() => {
        this.open();
        if (opts?.refuse) {
          this.serverSend(JSON.stringify({ t: 'closed', error: opts.refuse.error, detail: opts.refuse.detail }));
          this.serverClose(1000, opts.refuse.error);
        } else {
          const mode = opts?.hello ?? 'after_ready';
          if (mode === 'before_ready') this.serverSend(hostHello!);
          this.serverSend(JSON.stringify({ t: 'ready' }));
          if (mode === 'after_ready') this.serverSend(hostHello!);
          if (mode === 'bad') this.serverSend(new Uint8Array(66));
        }
      });
    }
  }

  return {
    requests,
    fakeFetch,
    WebSocketImpl: MockWebSocket as unknown as typeof WebSocket,
    getSocket: () => activeSocket!,
    sendPlain,
    secret,
  };
}

describe('selectDesktop', () => {
  const list: DesktopInfo[] = [
    { id: 'dsk_work', name: 'Work Mac', online: true },
    { id: 'dsk_home', name: 'Home Linux', online: false },
  ];

  it('selects named desktop case-insensitively by name or id', () => {
    expect(selectDesktop(list, 'work mac').id).toBe('dsk_work');
    expect(selectDesktop(list, 'DSK_WORK').id).toBe('dsk_work');
  });

  it('throws desktop_offline when named desktop is offline or missing', () => {
    expect(() => selectDesktop(list, 'Home Linux')).toThrow(DesktopBridgeError);
    try {
      selectDesktop(list, 'Home Linux');
    } catch (e) {
      expect((e as DesktopBridgeError).code).toBe('desktop_offline');
    }
    try {
      selectDesktop(list, 'Unknown Box');
    } catch (e) {
      expect((e as DesktopBridgeError).code).toBe('desktop_offline');
    }
  });

  it('selects the single online desktop when unnamed', () => {
    expect(selectDesktop(list).id).toBe('dsk_work');
  });

  it('throws desktop_required listing names when multiple desktops are online', () => {
    const twoOnline: DesktopInfo[] = [
      { id: 'dsk_1', name: 'Alpha', online: true },
      { id: 'dsk_2', name: 'Beta', online: true },
    ];
    expect(() => selectDesktop(twoOnline)).toThrow(DesktopBridgeError);
    try {
      selectDesktop(twoOnline);
    } catch (e) {
      const err = e as DesktopBridgeError;
      expect(err.code).toBe('desktop_required');
      expect(err.message).toContain('Alpha');
      expect(err.message).toContain('Beta');
    }
  });

  it('throws desktop_offline when no desktops are online', () => {
    try {
      selectDesktop([{ id: 'dsk_1', name: 'Alpha', online: false }]);
      expect.unreachable();
    } catch (e) {
      expect((e as DesktopBridgeError).code).toBe('desktop_offline');
    }
  });
});

describe('connectDesktopBridge', () => {
  it('completes handshake, forwards profile, sends subprotocols, and exchanges encrypted CDP', async () => {
    const h = await setupHarness({
      onHostCdp: async (msg, sendPlain) => {
        await sendPlain({ k: 'cdp', m: { id: msg.id, result: { echoed: msg.method } } });
      },
    });

    const bridge = await connectDesktopBridge({
      apiBase: 'https://unstuck.sh',
      apiPathPrefix: '/api/v1/desktops',
      token: 'uk_secret',
      profile: 'work',
      fetch: h.fakeFetch,
      WebSocketImpl: h.WebSocketImpl,
    });

    expect(bridge.desktop).toEqual({ id: 'dsk_1', name: 'Work Mac' });
    expect(bridge).toMatchObject({ keyed: false, words: null });
    expect(h.requests).toHaveLength(2);
    expect(h.requests[0]!.url).toBe('https://unstuck.sh/api/v1/desktops');
    expect((h.requests[0]!.init?.headers as Record<string, string>).authorization).toBe('Bearer uk_secret');
    expect(h.requests[1]!.url).toBe('https://unstuck.sh/api/v1/desktops/dsk_1/connect');
    expect(h.requests[1]!.body).toMatchObject({ profile: 'work' });
    expect(typeof (h.requests[1]!.body as { agentPublicKey: string }).agentPublicKey).toBe('string');

    const sock = h.getSocket();
    expect(sock.url).toBe('wss://relay.example.test/v1/desktop/dsk_1/agent');
    expect(sock.protocols).toEqual([DESKTOP_SUBPROTOCOL, DESKTOP_SECRET_PREFIX + h.secret]);

    const received: string[] = [];
    bridge.onCdpMessage((m) => received.push(m));
    bridge.sendCdp(JSON.stringify({ id: 1, method: 'Browser.getVersion' }));

    await vi.waitFor(() => expect(received).toHaveLength(1));
    expect(JSON.parse(received[0]!)).toEqual({ id: 1, result: { echoed: 'Browser.getVersion' } });

    await bridge.close();
  });

  it('handles multi-chunk large CDP payloads', async () => {
    const bigPayload = 'x'.repeat(DESKTOP_CHUNK_BYTES + 2048);
    const h = await setupHarness({
      onHostCdp: async (msg, sendPlain) => {
        await sendPlain({ k: 'cdp', m: { id: msg.id, result: { data: bigPayload } } });
      },
    });

    const bridge = await connectDesktopBridge({
      apiBase: 'https://relay.example.test',
      apiPathPrefix: '/v1/desktops',
      token: 'agent_key',
      fetch: h.fakeFetch,
      WebSocketImpl: h.WebSocketImpl,
    });

    const received: string[] = [];
    bridge.onCdpMessage((m) => received.push(m));
    bridge.sendCdp(JSON.stringify({ id: 7, method: 'Page.captureScreenshot', params: { blob: bigPayload } }));

    await vi.waitFor(() => expect(received).toHaveLength(1));
    expect(JSON.parse(received[0]!).result.data.length).toBe(bigPayload.length);

    await bridge.close();
  });

  it('delivers human_check events and supports unsubscribe', async () => {
    const h = await setupHarness();
    const bridge = await connectDesktopBridge({
      apiBase: 'https://relay.example.test',
      apiPathPrefix: '/v1/desktops',
      token: 'agent_key',
      fetch: h.fakeFetch,
      WebSocketImpl: h.WebSocketImpl,
    });

    const events: { check: HumanCheck; viewerUrl?: string }[] = [];
    const off = bridge.onHumanCheck((e) => events.push(e));
    const check: HumanCheck = {
      kind: 'challenge',
      vendor: 'cloudflare',
      ruleId: 'cf-turnstile',
      evidence: ['turnstile'],
      url: 'https://example.com',
      site: 'example.com',
    };

    await h.sendPlain({ k: 'event', name: 'human_check', check, viewerUrl: 'https://view.unstuck.sh/s/1' });
    await vi.waitFor(() => expect(events).toHaveLength(1));
    expect(events[0]).toEqual({ check, viewerUrl: 'https://view.unstuck.sh/s/1' });

    off();
    await h.sendPlain({ k: 'event', name: 'human_check', check });
    await new Promise((r) => setTimeout(r, 20));
    expect(events).toHaveLength(1);

    await bridge.close();
  });

  it('rejects with DesktopBridgeError on desktop_busy including key name', async () => {
    const h = await setupHarness({ refuse: { error: 'desktop_busy', detail: 'ci-runner' } });
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'agent_key',
        fetch: h.fakeFetch,
        WebSocketImpl: h.WebSocketImpl,
      }),
    ).rejects.toSatisfy((e: unknown) => {
      return (
        e instanceof DesktopBridgeError &&
        e.code === 'desktop_busy' &&
        e.detail === 'ci-runner' &&
        e.message.includes('ci-runner')
      );
    });
  });

  it('notifies onClose with DesktopError when host closes the tunnel', async () => {
    const h = await setupHarness();
    const bridge = await connectDesktopBridge({
      apiBase: 'https://relay.example.test',
      apiPathPrefix: '/v1/desktops',
      token: 'agent_key',
      fetch: h.fakeFetch,
      WebSocketImpl: h.WebSocketImpl,
    });

    const closed: { error?: string; detail?: string }[] = [];
    bridge.onClose((error, detail) => closed.push({ error, detail }));

    h.getSocket().serverSend(JSON.stringify({ t: 'closed', error: 'desktop_stopped' }));
    h.getSocket().serverClose(1000, 'desktop_stopped');

    await vi.waitFor(() => expect(closed).toHaveLength(1));
    expect(closed[0]!.error).toBe('desktop_stopped');
  });

  it('surfaces HTTP errors and desktop error codes from the API', async () => {
    const failFetch: typeof fetch = async () =>
      new Response(JSON.stringify({ error: 'relay_quota_exceeded' }), {
        status: 402,
        headers: { 'content-type': 'application/json' },
      });

    await expect(
      connectDesktopBridge({
        apiBase: 'https://unstuck.sh',
        apiPathPrefix: '/api/v1/desktops',
        token: 'uk_1',
        fetch: failFetch,
      }),
    ).rejects.toSatisfy((e: unknown) => e instanceof DesktopBridgeError && e.code === 'relay_quota_exceeded');

    const unauthFetch: typeof fetch = async () =>
      new Response(JSON.stringify({ error: 'unauthorized' }), { status: 401 });
    await expect(
      connectDesktopBridge({
        apiBase: 'https://unstuck.sh',
        apiPathPrefix: '/api/v1/desktops',
        token: 'uk_bad',
        fetch: unauthFetch,
      }),
    ).rejects.toThrow(/401/);

    const badJsonFetch: typeof fetch = async () => new Response('not-json', { status: 500, statusText: 'Server Error' });
    await expect(
      connectDesktopBridge({
        apiBase: 'https://unstuck.sh',
        apiPathPrefix: '/api/v1/desktops',
        token: 'uk_1',
        fetch: badJsonFetch,
      }),
    ).rejects.toThrow(/500/);
  });

  it('handles wrapped { desktops } response, corrupt ciphertext, unexpected close, timeout, and invalid CDP', async () => {
    expect(formatDesktopError('desktop_offline')).toBe('desktop is offline');
    expect(formatDesktopError('device_key_not_accepted')).toBe('this desktop could not confirm the key');
    expect(formatDesktopError('desktop_too_old')).toBe('this desktop (or relay) is too old for device keys');
    expect(formatDesktopError('desktop_offline', 'dropped')).toContain('dropped');
    expect(formatDesktopError('desktop_busy', 'ci')).toContain('ci');
    expect(formatDesktopError('desktop_required', 'A, B')).toContain('A, B');

    // Wrapped { desktops } + corrupt ciphertext closes with desktop_offline
    const h = await setupHarness();
    const wrappedFetch: typeof fetch = async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/desktops')) {
        return new Response(JSON.stringify({ desktops: [{ id: 'dsk_1', name: 'Work Mac', online: true }] }), {
          status: 200,
        });
      }
      return h.fakeFetch(input, init);
    };
    const bridge = await connectDesktopBridge({
      apiBase: 'https://relay.example.test',
      apiPathPrefix: '/v1/desktops',
      token: 'k',
      fetch: wrappedFetch,
      WebSocketImpl: h.WebSocketImpl,
    });

    // Invalid JSON and non-object CDP are silently ignored
    bridge.sendCdp('not-json');
    bridge.sendCdp('[1,2,3]');
    const closedEvents: (string | undefined)[] = [];
    const offClose = bridge.onClose((err) => closedEvents.push(err));
    const offCdp = bridge.onCdpMessage(() => {});
    offCdp();

    // Corrupt binary frame triggers channel decryption failure -> desktop_offline
    h.getSocket().serverSend(new Uint8Array([1, 2, 3, 4]));
    await vi.waitFor(() => expect(closedEvents).toEqual(['desktop_offline']));
    offClose();
    // Idempotent close & send after close
    bridge.sendCdp('{"id":1}');
    await bridge.close();

    // Connect timeout rejects with desktop_not_approved
    class HangingWs extends FakeSocket {
      constructor(url: string, protocols?: string | string[]) {
        super(url, protocols);
        queueMicrotask(() => this.open());
      }
    }
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h.fakeFetch,
        WebSocketImpl: HangingWs as unknown as typeof WebSocket,
        connectTimeoutMs: 15,
      }),
    ).rejects.toSatisfy((e: unknown) => e instanceof DesktopBridgeError && e.code === 'desktop_not_approved');

    // Socket error before ready rejects with desktop_offline
    class ErrorWs extends FakeSocket {
      constructor(url: string, protocols?: string | string[]) {
        super(url, protocols);
        queueMicrotask(() => this.onerror?.({}));
      }
    }
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h.fakeFetch,
        WebSocketImpl: ErrorWs as unknown as typeof WebSocket,
      }),
    ).rejects.toSatisfy((e: unknown) => e instanceof DesktopBridgeError && e.code === 'desktop_offline');

    // Socket close before ready with DesktopError reason propagates that error
    class EarlyCloseWs extends FakeSocket {
      constructor(url: string, protocols?: string | string[]) {
        super(url, protocols);
        queueMicrotask(() => this.serverClose(1000, 'desktop_denied'));
      }
    }
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h.fakeFetch,
        WebSocketImpl: EarlyCloseWs as unknown as typeof WebSocket,
      }),
    ).rejects.toSatisfy((e: unknown) => e instanceof DesktopBridgeError && e.code === 'desktop_denied');

    // Unexpected close after ready without prior { t: 'closed' } frame
    const h2 = await setupHarness();
    const bridge2 = await connectDesktopBridge({
      apiBase: 'https://relay.example.test',
      apiPathPrefix: '/v1/desktops',
      token: 'k',
      fetch: h2.fakeFetch,
      WebSocketImpl: h2.WebSocketImpl,
    });
    // Unknown control JSON, Blob/Uint8Array/non-binary frames, and rpc plaintext are safely handled
    h2.getSocket().serverSend('{"t":"unknown"}');
    h2.getSocket().onmessage?.({ data: 12345 });
    await h2.sendPlain({ k: 'rpc', m: { op: 'noop' } });
    const received2: string[] = [];
    bridge2.onCdpMessage((m) => received2.push(m));
    const chunksForBlob = await (async () => {
      const sock = h2.getSocket();
      const orig = sock.serverSend.bind(sock);
      const captured: Uint8Array[] = [];
      sock.serverSend = (d) => {
        if (d instanceof Uint8Array) captured.push(d);
        else orig(d);
      };
      await h2.sendPlain({ k: 'cdp', m: { id: 99, result: {} } });
      await h2.sendPlain({ k: 'cdp', m: { id: 100, result: {} } });
      sock.serverSend = orig;
      return captured;
    })();
    h2.getSocket().onmessage?.({ data: chunksForBlob[0]! }); // Uint8Array view
    h2.getSocket().onmessage?.({ data: new Blob([chunksForBlob[1]! as Uint8Array<ArrayBuffer>]) }); // Blob
    await vi.waitFor(() => expect(received2).toHaveLength(2));

    const unexpected: (string | undefined)[] = [];
    bridge2.onClose((err) => unexpected.push(err));
    h2.getSocket().serverClose(1006, '');
    await vi.waitFor(() => expect(unexpected).toEqual(['desktop_offline']));

    // Connect endpoint HTTP failure
    const failConnectFetch: typeof fetch = async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/desktops')) {
        return new Response(JSON.stringify([{ id: 'dsk_1', name: 'Work Mac', online: true }]), { status: 200 });
      }
      return new Response(JSON.stringify({ message: 'connect failed' }), { status: 503 });
    };
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: failConnectFetch,
      }),
    ).rejects.toThrow(/503/);
  });

  it('derives the channel only from the desktop hello frame, sent before or after ready', async () => {
    for (const hello of ['before_ready', 'after_ready'] as const) {
      const h = await setupHarness({
        hello,
        onHostCdp: async (m, send) => send({ k: 'cdp', m: { id: m.id, result: { hello } } }),
      });
      const bridge = await connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h.fakeFetch,
        WebSocketImpl: h.WebSocketImpl,
      });
      const got: string[] = [];
      bridge.onCdpMessage((m) => got.push(m));
      bridge.sendCdp(JSON.stringify({ id: 7, method: 'Browser.getVersion' }));
      await vi.waitFor(() => expect(got).toEqual([JSON.stringify({ id: 7, result: { hello } })]));
      await bridge.close();
    }
  });

  it('fails the connect on a malformed hello and times out without one', async () => {
    const bad = await setupHarness({ hello: 'bad' });
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: bad.fakeFetch,
        WebSocketImpl: bad.WebSocketImpl,
      }),
    ).rejects.toSatisfy(
      (e: unknown) => e instanceof DesktopBridgeError && e.code === 'desktop_offline' && e.message.includes('handshake failed'),
    );
    expect(bad.getSocket().closeCalls).toHaveLength(1);

    const none = await setupHarness({ hello: 'none' });
    await expect(
      connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: none.fakeFetch,
        WebSocketImpl: none.WebSocketImpl,
        connectTimeoutMs: 30,
      }),
    ).rejects.toSatisfy((e: unknown) => e instanceof DesktopBridgeError && e.code === 'desktop_not_approved');
  });

  it('catches ws.send and binary read failures without unhandled rejections and closes with desktop_offline', async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => unhandled.push(reason);
    process.on('unhandledRejection', onUnhandled);
    try {
      // 1. ws.send throws during sendCdp
      const h1 = await setupHarness();
      const b1 = await connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h1.fakeFetch,
        WebSocketImpl: h1.WebSocketImpl,
      });
      const closed1: { error?: string; detail?: string }[] = [];
      b1.onClose((error, detail) => closed1.push({ error, detail }));
      h1.getSocket().send = () => {
        throw new Error('socket broken');
      };
      b1.sendCdp(JSON.stringify({ id: 1, method: 'Browser.getVersion' }));
      await vi.waitFor(() => expect(closed1).toHaveLength(1));
      expect(closed1[0]).toEqual({ error: 'desktop_offline', detail: 'send failed' });

      // 2. Blob.arrayBuffer rejects during onmessage
      const h2 = await setupHarness();
      const b2 = await connectDesktopBridge({
        apiBase: 'https://relay.example.test',
        apiPathPrefix: '/v1/desktops',
        token: 'k',
        fetch: h2.fakeFetch,
        WebSocketImpl: h2.WebSocketImpl,
      });
      const closed2: { error?: string; detail?: string }[] = [];
      b2.onClose((error, detail) => closed2.push({ error, detail }));
      const badBlob = new Blob([new Uint8Array([1, 2, 3])]);
      badBlob.arrayBuffer = () => Promise.reject(new Error('blob read failed'));
      h2.getSocket().onmessage?.({ data: badBlob });
      await vi.waitFor(() => expect(closed2).toHaveLength(1));
      expect(closed2[0]).toEqual({ error: 'desktop_offline', detail: 'channel read failed' });

      await new Promise((r) => setTimeout(r, 20));
      expect(unhandled).toEqual([]);
    } finally {
      process.off('unhandledRejection', onUnhandled);
    }
  });
});
