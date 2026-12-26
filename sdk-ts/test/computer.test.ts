import { inspect } from 'node:util';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeComputer, KEY_LINE, type FakeComputerOptions } from '@velmlabs/unstuck-core/testing/computer';
import { ComputerError, UnstuckConfigError, openComputer, type ComputerOptions, type RemoteComputer } from '../src/index';
import { openComputer as openOnEdge } from '../src/edge';

const RELAY = { relay: 'wss://relay.example.test', agentKey: 'ak_secret' };
const open: RemoteComputer[] = [];

async function desktopFor(o?: FakeComputerOptions) {
  const desktop = await fakeComputer(o);
  vi.stubGlobal('WebSocket', desktop.WebSocketImpl);
  const calls: { url: string; auth: string | null }[] = [];
  const fetch = ((url: string, init?: RequestInit) => {
    calls.push({ url: String(url), auth: new Headers(init?.headers).get('authorization') });
    return desktop.fetch(url, init);
  }) as typeof globalThis.fetch;
  return { desktop, fetch, calls };
}
const keep = (c: RemoteComputer) => (open.push(c), c);
const error = (p: Promise<unknown>) => p.then(() => { throw new Error('did not reject'); }, (e: unknown) => e as ComputerError);

beforeEach(() => {
  for (const name of ['UNSTUCK_API_KEY', 'UNSTUCK_RELAY_URL', 'UNSTUCK_AGENT_KEY', 'UNSTUCK_DEVICE_KEY', 'UNSTUCK_CLOUD_API']) vi.stubEnv(name, undefined);
});
afterEach(() => {
  open.splice(0).forEach((c) => c.close());
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe('openComputer', () => {
  it('gives a desktop a goal through a relay of your own', async () => {
    const { desktop, fetch, calls } = await desktopFor();
    const computer = keep(await openComputer({ ...RELAY, deviceKey: KEY_LINE, desktop: 'work mac', fetch }));
    const lines: string[] = [];
    const goal = computer.goal('Write a note', { onActivity: (l) => lines.push(l.text) });
    await vi.waitFor(() => expect(computer.status().state).toBe('working'));
    desktop.activity('Opened Notes');
    desktop.finish({ text: 'Written.' });
    expect(await goal).toMatchObject({ ok: true, text: 'Written.' });
    expect(lines).toEqual(['Opened Notes']);
    expect(calls[0]).toEqual({ url: 'https://relay.example.test/v1/desktops', auth: 'Bearer ak_secret' });
  });

  it('uses Unstuck Cloud and the environment on Node', async () => {
    const { fetch, calls } = await desktopFor();
    vi.stubEnv('UNSTUCK_API_KEY', 'uk_secret');
    vi.stubEnv('UNSTUCK_DEVICE_KEY', KEY_LINE);
    vi.stubEnv('UNSTUCK_CLOUD_API', 'https://cloud.example.test/');
    keep(await openComputer({ fetch }));
    expect(calls[0]).toEqual({ url: 'https://cloud.example.test/api/v1/desktops', auth: 'Bearer uk_secret' });
  });

  it('takes only options, never the environment, on the edge entry', async () => {
    const { fetch, calls } = await desktopFor();
    vi.stubEnv('UNSTUCK_DEVICE_KEY', KEY_LINE);
    expect((await error(openOnEdge({ ...RELAY, fetch }))).code).toBe('device_key_required');
    expect(calls).toEqual([]);
    keep(await openOnEdge({ ...RELAY, deviceKey: KEY_LINE, fetch }));
  });

  it('without a device key nothing is sent', async () => {
    const { fetch, calls } = await desktopFor();
    const e = await error(openComputer({ ...RELAY, fetch }));
    expect(e).toBeInstanceOf(ComputerError);
    expect(e.code).toBe('device_key_required');
    for (const [opts, message] of [
      [{ ...RELAY, deviceKey: '' }, 'deviceKey is set but empty'],
      [{ ...RELAY, deviceKey: 'udk_x' }, 'deviceKey is not a device key'],
      [{ deviceKey: KEY_LINE }, /^openComputer\(\) needs apiKey/],
      [{ relay: RELAY.relay, deviceKey: KEY_LINE }, /^openComputer\(\) with a self-hosted relay needs agentKey/],
      [{ ...RELAY, apiKey: 'uk', deviceKey: KEY_LINE }, /not both/],
    ] as [ComputerOptions, string | RegExp][]) {
      const config = await error(openComputer({ ...opts, fetch }));
      expect(config).toBeInstanceOf(UnstuckConfigError);
      expect(config.message).toMatch(message);
    }
    await expect(openComputer()).rejects.toBeInstanceOf(UnstuckConfigError);
    expect(calls).toEqual([]);
  });

  it('never shows the keys, in the object or in an error', async () => {
    const { fetch } = await desktopFor();
    const computer = keep(await openComputer({ ...RELAY, deviceKey: KEY_LINE, fetch }));
    const refused = await desktopFor({ refuse: 'desktop_busy' });
    const e = await error(openComputer({ ...RELAY, deviceKey: KEY_LINE, fetch: refused.fetch }));
    expect(e.code).toBe('desktop_busy');
    for (const shown of [inspect(computer, { showHidden: true, depth: 9 }), JSON.stringify(computer), inspect(e, { showHidden: true, depth: 9 })]) {
      expect(shown).not.toContain('udk_');
      expect(shown).not.toContain('ak_secret');
    }
  });
});
