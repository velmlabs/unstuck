import { describe, it, expect } from 'vitest';
import {
  parseAppToSidecar,
  parseSidecarToApp,
  serializeSidecarMessage,
  type AppToSidecar,
  type SidecarToApp,
} from '../../src/desktop/app-protocol';

describe('app-protocol', () => {
  it('parses all valid AppToSidecar messages', () => {
    const valid: AppToSidecar[] = [
      {
        t: 'start',
        relayUrl: 'wss://relay.unstuck.sh',
        desktopToken: 'dtok-123',
        privateKeyJwk: { kty: 'EC', crv: 'P-256', x: 'a', y: 'b', d: 'c' },
        profilesDir: '/tmp/profiles',
        downloadsDir: '/tmp/downloads',
        allowPrivate: false,
        askEveryConnect: true,
        allowedKeys: [{ keyId: 'key_1', profileId: 'agent' }],
      },
      {
        t: 'start',
        relayUrl: 'wss://relay.unstuck.sh',
        desktopToken: 'dtok-123',
        privateKeyJwk: { kty: 'EC' },
        profilesDir: '/p',
        downloadsDir: '/d',
        allowPrivate: false,
        askEveryConnect: true,
        allowedKeys: [],
        devices: [{ id: 'ab2c3d4e', name: 'Posting agent', kind: 'agent', key: 'AAAA' }],
        onlyKeyed: true,
      },
      { t: 'devices', devices: [], onlyKeyed: false },
      { t: 'devices', devices: [{ id: 'ab2c3d4e', name: 'My phone', kind: 'phone', key: 'not a key' }], onlyKeyed: true },
      { t: 'approve', sessionId: 's1', decision: 'once' },
      { t: 'approve', sessionId: 's1', decision: 'always' },
      { t: 'approve', sessionId: 's1', decision: 'deny' },
      { t: 'stop_agent' },
      { t: 'open_agent_browser' },
      { t: 'open_agent_browser', profileId: 'agent' },
      { t: 'profile_list' },
      { t: 'profile_create', name: 'Work' },
      { t: 'profile_rename', id: 'work', name: 'Work 2' },
      { t: 'profile_wipe', id: 'work' },
      { t: 'profile_delete', id: 'work' },
      { t: 'profile_sites', id: 'work' },
      { t: 'profile_clear_site', id: 'work', domain: 'github.com' },
      { t: 'needs_you_answer', outcome: 'done' },
      { t: 'needs_you_answer', outcome: 'cant_solve' },
      { t: 'cu_out', sessionId: 's1', m: { t: 'status' } },
      { t: 'cu_end', sessionId: 's1', error: 'desktop_stopped' },
      { t: 'settings', allowPrivate: true, askEveryConnect: false, allowedKeys: [] },
      { t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [{ keyId: 'key_1', profileId: 'work' }] },
      { t: 'quit' },
    ];

    for (const msg of valid) {
      expect(parseAppToSidecar(JSON.stringify(msg))).toEqual(msg);
    }
  });

  it('rejects malformed or invalid AppToSidecar messages', () => {
    const invalid = [
      'not json',
      'null',
      '[]',
      '{}',
      JSON.stringify({ t: 'unknown' }),
      JSON.stringify({ t: 'start', relayUrl: 'wss://r' }), // missing fields
      JSON.stringify({
        t: 'start',
        relayUrl: 'wss://r',
        desktopToken: 'tok',
        privateKeyJwk: null,
        profilesDir: '/p',
        downloadsDir: '/d',
        allowPrivate: false,
        askEveryConnect: false,
        allowedKeys: [],
      }),
      JSON.stringify({
        t: 'start',
        relayUrl: 'wss://r',
        desktopToken: 'tok',
        privateKeyJwk: { kty: 'EC' },
        profilesDir: '/p',
        downloadsDir: '/d',
        allowPrivate: false,
        askEveryConnect: false,
        allowedKeys: [123],
      }),
      JSON.stringify({ t: 'approve', sessionId: 's1', decision: 'maybe' }),
      JSON.stringify({ t: 'approve', sessionId: '', decision: 'once' }),
      JSON.stringify({ t: 'open_agent_browser', profileId: 123 }),
      JSON.stringify({ t: 'profile_create', name: 123 }),
      JSON.stringify({ t: 'profile_rename', id: 'a' }),
      JSON.stringify({ t: 'profile_wipe', id: '' }),
      JSON.stringify({ t: 'profile_delete', id: 42 }),
      JSON.stringify({ t: 'profile_sites', id: '' }),
      JSON.stringify({ t: 'profile_clear_site', id: 'work', domain: '' }),
      JSON.stringify({ t: 'profile_clear_site', id: '', domain: 'github.com' }),
      JSON.stringify({ t: 'needs_you_answer', outcome: 'skip' }),
      JSON.stringify({ t: 'cu_out', sessionId: 's1' }),
      JSON.stringify({ t: 'cu_out', sessionId: '', m: {} }),
      JSON.stringify({ t: 'cu_end', sessionId: 's1', error: 'nope' }),
      JSON.stringify({ t: 'cu_end', error: 'desktop_stopped' }),
      JSON.stringify({ t: 'settings', allowPrivate: 'yes', askEveryConnect: false, allowedKeys: [] }),
      // allowedKeys are { keyId, profileId } pairs, not key hints.
      JSON.stringify({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: ['uk_1234'] }),
      JSON.stringify({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [{ keyId: 'k' }] }),
      JSON.stringify({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [{ keyId: '', profileId: 'p' }] }),
      JSON.stringify({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [null] }),
    ];

    for (const raw of invalid) {
      expect(parseAppToSidecar(raw), raw).toBeNull();
    }
  });

  it('drops device entries it cannot use, and says so without quoting them', () => {
    const good = { id: 'ab2c3d4e', name: 'A', kind: 'agent', key: 'AAAA' };
    const bad = [{ id: 'SECRET' }, { name: 1 }, { kind: 'SECRET' }, { key: null }].map((x) => ({ ...good, ...x }));
    const start = { t: 'start', relayUrl: 'wss://r', desktopToken: 'tok', privateKeyJwk: { kty: 'EC' }, profilesDir: '/p', downloadsDir: '/d', allowPrivate: false, askEveryConnect: false, allowedKeys: [] };
    const parse = (msg: object) => {
      const warnings: string[] = [];
      return { msg: parseAppToSidecar(JSON.stringify(msg), (w) => warnings.push(w)), warnings };
    };
    const dropped = ['damaged device entries ignored: 5'];
    const unusable = ['unusable device list: no device is accepted'];
    const devices = [...bad, null, good];

    expect(parse({ t: 'devices', devices, onlyKeyed: true })).toEqual({ msg: { t: 'devices', devices: [good], onlyKeyed: true }, warnings: dropped });
    expect(parse({ ...start, devices, onlyKeyed: true })).toEqual({ msg: { ...start, devices: [good], onlyKeyed: true }, warnings: dropped });
    for (const x of [{ devices: 'SECRET', onlyKeyed: true }, { devices: [good], onlyKeyed: 1 }, {}]) {
      expect(parse({ t: 'devices', ...x })).toEqual({ msg: { t: 'devices', devices: [] }, warnings: unusable });
    }
    expect(parse({ ...start, devices: {} })).toEqual({ msg: { ...start, devices: [] }, warnings: unusable });
    expect(parse({ ...start, devices: [good], onlyKeyed: 1 })).toEqual({
      msg: { ...start, devices: [good], onlyKeyed: true },
      warnings: ['unusable setting onlyKeyed: only agents with a device key are accepted'],
    });
  });

  it('serializes and parses all valid SidecarToApp messages', () => {
    const valid: SidecarToApp[] = [
      { t: 'status', state: 'ready' },
      { t: 'status', state: 'offline' },
      {
        t: 'status',
        state: 'agent',
        agent: {
          keyName: 'Claude',
          profileId: 'agent',
          profileName: 'Agent',
          keyed: true,
          deviceId: 'ab2c3d4e',
          site: 'example.com',
          tabs: [{ id: 't1', title: 'Example', url: 'https://example.com' }],
        },
      },
      { t: 'status', state: 'needs_you', agent: { keyName: 'Claude', profileId: 'agent', profileName: 'Agent', keyed: false, site: 'bank.com' } },
      { t: 'profiles', profiles: [{ id: 'agent', name: 'Agent', isDefault: true, active: false }] },
      {
        t: 'profile_sites',
        id: 'agent',
        sites: [
          { domain: 'github.com', cookieCount: 3 },
          { domain: 'linear.app', cookieCount: 1 },
        ],
      },
      {
        t: 'approve_request',
        sessionId: 's1',
        keyId: 'key_1',
        keyName: 'Claude',
        keyHint: 'uk_1234',
        profileId: 'agent',
        profileName: 'Agent',
        keyed: false,
      },
      { t: 'device_used', id: 'ab2c3d4e', at: 1700000000000 },
      { t: 'cu_open', sessionId: 's1', deviceId: 'ab2c3d4e', kind: 'phone', name: 'My phone' },
      { t: 'cu_in', sessionId: 's1', m: { t: 'apps' } },
      { t: 'cu_close', sessionId: 's1' },
      { t: 'approval_closed', sessionId: 's1' },
      { t: 'needs_you', site: 'bank.com', kind: 'challenge' },
      { t: 'activity', at: 1700000000000, text: 'Connected' },
      { t: 'error', error: 'auth_revoked' },
      { t: 'error', error: 'chrome_missing', detail: 'no chrome' },
      { t: 'error', error: 'profile_error', detail: 'cannot delete default' },
      { t: 'always_allowed', keyId: 'key_1', keyHint: 'uk_1234', keyName: 'Claude', profileId: 'agent', profileName: 'Agent' },
    ];

    for (const msg of valid) {
      const raw = serializeSidecarMessage(msg);
      expect(parseSidecarToApp(raw)).toEqual(msg);
    }
  });

  it('rejects malformed or invalid SidecarToApp messages', () => {
    const invalid = [
      'not json',
      '{}',
      JSON.stringify({ t: 'status', state: 'bogus' }),
      JSON.stringify({ t: 'status', state: 'agent', agent: { keyName: 123 } }),
      JSON.stringify({ t: 'status', state: 'agent', agent: { keyName: 'A', profileId: 'p', profileName: 'P' } }),
      JSON.stringify({ t: 'status', state: 'agent', agent: { keyName: 'A', profileId: 'p', profileName: 'P', keyed: true, deviceId: 1 } }),
      JSON.stringify({ t: 'approve_request', sessionId: 's1', keyId: 'k', keyName: 'A', keyHint: 'h', profileId: 'p', profileName: 'P' }),
      JSON.stringify({ t: 'approve_request', sessionId: 's1', keyId: 'k', keyName: 'A', keyHint: 'h', profileId: 'p', profileName: 'P', keyed: true, deviceId: 1 }),
      JSON.stringify({ t: 'device_used', id: '', at: 1 }),
      JSON.stringify({ t: 'device_used', id: 'ab2c3d4e' }),
      JSON.stringify({ t: 'profiles', profiles: 'bad' }),
      JSON.stringify({ t: 'profiles', profiles: [{ id: 'a' }] }),
      JSON.stringify({ t: 'profile_sites', id: '', sites: [] }),
      JSON.stringify({ t: 'profile_sites', id: 'agent', sites: [{ domain: 'x.com', cookieCount: -1 }] }),
      JSON.stringify({ t: 'approve_request', sessionId: 's1' }),
      JSON.stringify({ t: 'cu_open', sessionId: 's1', deviceId: 'ab2c3d4e', kind: 'tablet', name: 'X' }),
      JSON.stringify({ t: 'cu_open', sessionId: 's1', deviceId: 'ab2c3d4e', kind: 'phone' }),
      JSON.stringify({ t: 'cu_open', sessionId: 's1', deviceId: '', kind: 'phone', name: 'X' }),
      JSON.stringify({ t: 'cu_open', deviceId: 'ab2c3d4e', kind: 'phone', name: 'X' }),
      JSON.stringify({ t: 'cu_in', sessionId: 's1', m: [] }),
      JSON.stringify({ t: 'cu_in', m: {} }),
      JSON.stringify({ t: 'cu_close', sessionId: '' }),
      JSON.stringify({ t: 'approval_closed' }),
      JSON.stringify({ t: 'needs_you', site: 'x', kind: 'nope' }),
      JSON.stringify({ t: 'activity', at: 'now', text: 'hi' }),
      JSON.stringify({ t: 'error', error: 'not_a_valid_error' }),
      JSON.stringify({ t: 'always_allowed', keyHint: 5 }),
      JSON.stringify({ t: 'always_allowed', keyHint: 'uk_1234' }),
      JSON.stringify({ t: 'approve_request', sessionId: 's1', keyName: 'Claude', keyHint: 'uk_1234', profileName: 'Agent' }),
    ];

    for (const raw of invalid) {
      expect(parseSidecarToApp(raw), raw).toBeNull();
    }
  });
});
