import { describe, expect, it } from 'vitest';
import {
  DESKTOP_ERRORS,
  DESKTOP_LIMITS,
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  DESKTOP_TOKEN_PREFIX,
  Methods,
  PROTOCOL_MINOR,
  desktopSubprotocol,
  pickDesktopProtocol,
  tagFrame,
  untagFrame,
  parseDesktopPlaintext,
  parseHostToRelay,
  parseRelayToDesktopAgent,
  parseRelayToHost,
  type DesktopError,
  type DesktopPlaintext,
  type EngineCapability,
  type HostToRelay,
  type RelayToDesktopAgent,
  type RelayToHost,
} from '../src';

describe('desktop relay constants and protocol minor 4', () => {
  it('exports the exact subprotocol, prefixes, limits, errors, and minor 4 additions', () => {
    expect(DESKTOP_SUBPROTOCOL).toBe('unstuck-desktop.1');
    expect(DESKTOP_TOKEN_PREFIX).toBe('dtok.');
    expect(DESKTOP_SECRET_PREFIX).toBe('dsec.');
    expect(DESKTOP_LIMITS).toEqual({
      chunkMax: 262144 + 64,
      idleMs: 600_000,
      heartbeatMs: 30_000,
      graceMs: 30_000,
      bytesPerWindow: 64 * 1024 * 1024,
      byteWindowMs: 10_000,
      approvalMs: 120_000,
      confirmMs: 10_000,
      admitMs: 160_000,
    });
    expect(DESKTOP_ERRORS).toEqual([
      'desktop_offline',
      'desktop_busy',
      'desktop_denied',
      'desktop_not_approved',
      'desktop_stopped',
      'desktop_required',
      'relay_quota_exceeded',
      'chrome_missing',
      'device_key_not_accepted',
      'desktop_too_old',
    ]);
    expect(PROTOCOL_MINOR).toBe(4);
    expect(Methods.desktopConnect).toBe('desktop.connect');
    const cap: EngineCapability = 'desktop';
    expect(cap).toBe('desktop');
  });
});

describe('parseRelayToHost', () => {
  it.each<RelayToHost>([
    {
      t: 'agent',
      sessionId: 'sess_1234567890abcdef',
      keyId: 'key_01HZX',
      keyName: 'tiktok-bot',
      keyHint: 'a1b2',
      agentPublicKey: 'BFakeAgentPubKeyBase64Url',
      credential: 'uds_credential123',
    },
    {
      t: 'agent',
      sessionId: 'sess_1234567890abcdef',
      keyId: 'key_01HZX',
      keyName: 'tiktok-bot',
      keyHint: 'a1b2',
      agentPublicKey: 'BFakeAgentPubKeyBase64Url',
      credential: 'uds_credential123',
      profile: 'Work',
    },
    ...(
      [
        { keyed: true, purpose: 'browser', channel: 1 },
        { keyed: false, purpose: 'computer-use', channel: 2 ** 32 - 1 },
      ] as const
    ).map((extra): RelayToHost => ({
      t: 'agent',
      sessionId: 's1',
      keyId: 'key_01HZX',
      keyName: 'k',
      keyHint: 'h',
      agentPublicKey: 'pk',
      credential: 'c',
      ...extra,
    })),
    { t: 'agent_gone', sessionId: 'sess_1234567890abcdef', reason: 'socket_closed' },
    { t: 'ping' },
  ])('parses valid frame %j', (frame) => {
    expect(parseRelayToHost(JSON.stringify(frame))).toEqual(frame);
  });

  it.each([
    'not json',
    'null',
    '42',
    '[]',
    '{"t":"unknown"}',
    '{"t":"ping","extra":1}',
    '{"t":"agent","sessionId":"s1","keyName":"k","keyHint":"h","agentPublicKey":"pk"}',
    '{"t":"agent","sessionId":"s1","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c"}',
    '{"t":"agent","sessionId":"s1","keyId":"","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c"}',
    '{"t":"agent","sessionId":"","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c"}',
    '{"t":"agent","sessionId":123,"keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c"}',
    '{"t":"agent","sessionId":"s1","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c","profile":42}',
    '{"t":"agent","sessionId":"s1","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c","extra":true}',
    '{"t":"agent_gone","sessionId":"s1"}',
    '{"t":"agent_gone","sessionId":"s1","reason":99}',
    ...[
      '"keyed":"yes"',
      '"purpose":"x"',
      '"purpose":1',
      '"channel":0',
      '"channel":-1',
      '"channel":1.5',
      '"channel":"1"',
      `"channel":${2 ** 32}`,
    ].map((extra) => `{"t":"agent","sessionId":"s1","keyId":"i","keyName":"k","keyHint":"h","agentPublicKey":"pk","credential":"c",${extra}}`),
  ])('rejects invalid frame %s', (raw) => {
    expect(parseRelayToHost(raw)).toBeNull();
  });
});

describe('parseHostToRelay', () => {
  it.each<HostToRelay>([
    { t: 'accept', sessionId: 'sess_1' },
    { t: 'admitted', sessionId: 'sess_1' },
    { t: 'refuse', sessionId: 'sess_1', error: 'desktop_denied' },
    { t: 'refuse', sessionId: 'sess_1', error: 'desktop_denied', detail: 'unknown profile: foo' },
    { t: 'pong' },
    { t: 'end', sessionId: 'sess_1', error: 'desktop_stopped' },
  ])('parses valid frame %j', (frame) => {
    expect(parseHostToRelay(JSON.stringify(frame))).toEqual(frame);
  });

  it.each(DESKTOP_ERRORS)('accepts DesktopError %s in refuse and end', (error: DesktopError) => {
    expect(parseHostToRelay(JSON.stringify({ t: 'refuse', sessionId: 's1', error }))).toEqual({
      t: 'refuse',
      sessionId: 's1',
      error,
    });
    expect(parseHostToRelay(JSON.stringify({ t: 'end', sessionId: 's1', error }))).toEqual({
      t: 'end',
      sessionId: 's1',
      error,
    });
  });

  it.each([
    'not json',
    '{"t":"unknown"}',
    '{"t":"pong","x":1}',
    '{"t":"accept"}',
    '{"t":"admitted"}',
    '{"t":"admitted","sessionId":""}',
    '{"t":"admitted","sessionId":"s1","extra":1}',
    '{"t":"accept","sessionId":""}',
    '{"t":"accept","sessionId":7}',
    '{"t":"refuse","sessionId":"s1","error":"not_a_desktop_error"}',
    '{"t":"refuse","sessionId":"s1","error":"desktop_busy","detail":123}',
    '{"t":"refuse","sessionId":"s1","error":"desktop_busy","extra":1}',
    '{"t":"end","sessionId":"s1","error":"not_a_desktop_error"}',
    '{"t":"end","sessionId":"s1"}',
  ])('rejects invalid frame %s', (raw) => {
    expect(parseHostToRelay(raw)).toBeNull();
  });
});

describe('parseRelayToDesktopAgent', () => {
  it('parses ready and closed frames', () => {
    expect(parseRelayToDesktopAgent('{"t":"ready"}')).toEqual({ t: 'ready' });
    for (const error of DESKTOP_ERRORS) {
      const closed: RelayToDesktopAgent = { t: 'closed', error };
      expect(parseRelayToDesktopAgent(JSON.stringify(closed))).toEqual(closed);
    }
    expect(
      parseRelayToDesktopAgent(JSON.stringify({ t: 'closed', error: 'desktop_busy', detail: 'tiktok-bot' })),
    ).toEqual({ t: 'closed', error: 'desktop_busy', detail: 'tiktok-bot' });
  });

  it.each([
    'not json',
    '{"t":"unknown"}',
    '{"t":"ready","extra":1}',
    '{"t":"closed"}',
    '{"t":"closed","error":"unknown_error"}',
    '{"t":"closed","error":123}',
    '{"t":"closed","error":"desktop_offline","detail":false}',
    '{"t":"closed","error":"desktop_offline","extra":1}',
  ])('rejects invalid frame %s', (raw) => {
    expect(parseRelayToDesktopAgent(raw)).toBeNull();
  });
});

describe('parseDesktopPlaintext', () => {
  it.each<DesktopPlaintext>([
    { k: 'cdp', m: { id: 1, method: 'Page.navigate', params: { url: 'https://example.com/' } } },
    { k: 'rpc', m: { id: 2, method: 'guard.detect', params: { guardId: 'g1' } } },
    {
      k: 'event',
      name: 'human_check',
      check: {
        kind: 'challenge',
        vendor: 'cloudflare',
        ruleId: 'cloudflare.interstitial',
        evidence: ['title'],
        url: 'https://example.com/',
        site: 'example.com',
      },
    },
    {
      k: 'event',
      name: 'human_check',
      check: {
        kind: 'login',
        ruleId: 'generic.login',
        evidence: ['input[type=password]'],
        url: 'https://example.com/login',
        site: 'example.com',
      },
      viewerUrl: 'https://view.unstuck.sh/#t=tok',
    },
    { k: 'gate', state: 'waiting' },
    { k: 'gate', state: 'open' },
  ])('parses valid plaintext envelope %j', (msg) => {
    expect(parseDesktopPlaintext(JSON.stringify(msg))).toEqual(msg);
  });

  it.each([
    'not json',
    '{"k":"other","m":{}}',
    '{"k":"gate"}',
    '{"k":"gate","state":"closed"}',
    '{"k":"gate","state":"open","extra":1}',
    '{"k":"cdp","m":null}',
    '{"k":"cdp","m":[1,2]}',
    '{"k":"cdp","m":"str"}',
    '{"k":"cdp","m":{},"extra":1}',
    '{"k":"rpc","m":42}',
    '{"k":"event","name":"other","check":{"kind":"challenge","ruleId":"r","evidence":[],"url":"u","site":"s"}}',
    '{"k":"event","name":"human_check","check":{"kind":"invalid","ruleId":"r","evidence":[],"url":"u","site":"s"}}',
    '{"k":"event","name":"human_check","check":{"kind":"challenge","vendor":"bad","ruleId":"r","evidence":[],"url":"u","site":"s"}}',
    '{"k":"event","name":"human_check","check":{"kind":"challenge","ruleId":"r","evidence":[1],"url":"u","site":"s"}}',
    '{"k":"event","name":"human_check","check":{"kind":"challenge","ruleId":"r","evidence":[],"url":"u","site":"s"},"viewerUrl":123}',
  ])('rejects invalid plaintext envelope %s', (raw) => {
    expect(parseDesktopPlaintext(raw)).toBeNull();
  });
});

describe('relay protocol versions', () => {
  it('names version 2 beside the unchanged version 1', () => {
    expect(DESKTOP_SUBPROTOCOL_2).toBe('unstuck-desktop.2');
    expect(desktopSubprotocol(1)).toBe(DESKTOP_SUBPROTOCOL);
    expect(desktopSubprotocol(2)).toBe(DESKTOP_SUBPROTOCOL_2);
  });

  it.each([
    [['unstuck-desktop.2', 'unstuck-desktop.1', 'dtok.x'], 2],
    [['unstuck-desktop.1', 'unstuck-desktop.2'], 2],
    [['unstuck-desktop.2'], 2],
    [['unstuck-desktop.1', 'dtok.x'], 1],
    [['dtok.x'], null],
    [['unstuck-desktop.3', 'unstuck-desktop.20'], null],
    [[], null],
  ] as const)('picks from %j: %j', (offered, version) => {
    expect(pickDesktopProtocol([...offered])).toBe(version);
  });
});

describe('tagged frames', () => {
  it.each([1, 7, 0x01020304, 2 ** 32 - 1])('round-trips channel %i', (channel) => {
    const chunk = new Uint8Array([9, 8, 7]);
    const frame = tagFrame(channel, chunk);
    expect(frame).toHaveLength(7);
    expect(untagFrame(frame)).toEqual({ channel, chunk });
  });

  it('writes the channel big-endian, then the chunk', () => {
    expect([...tagFrame(0x01020304, new Uint8Array([5]))]).toEqual([1, 2, 3, 4, 5]);
  });

  it.each([0, -1, 1.5, NaN, 2 ** 32])('refuses to tag with channel %s', (channel) => {
    expect(() => tagFrame(channel, new Uint8Array([5]))).toThrow(RangeError);
  });

  it('reads a frame that starts inside a larger buffer', () => {
    const buffer = new Uint8Array([0xff, 0xff, 0, 0, 0, 7, 42, 0xff]);
    expect(untagFrame(buffer.subarray(2, 7))).toEqual({ channel: 7, chunk: new Uint8Array([42]) });
  });

  it.each([[[]], [[0, 0, 0]], [[0, 0, 0, 7]], [[0, 0, 0, 0, 1]]])('refuses %j', (bytes) => {
    expect(untagFrame(new Uint8Array(bytes))).toBeNull();
  });
});
