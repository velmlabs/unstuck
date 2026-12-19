import { describe, it, expect, afterEach } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createDesktopEphemeralKey } from '@velmlabs/unstuck-protocol';
import { main } from '../src/cli';

const dirs: string[] = [];
function tmpDir(): string {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-relay-cli-'));
  dirs.push(d);
  return d;
}

afterEach(() => {
  for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

const io = () => {
  const out: string[] = [];
  const stdoutOut: string[] = [];
  return {
    out,
    stdoutOut,
    stdout: { write: (s: string) => void stdoutOut.push(s) },
    stderr: { write: (s: string) => void out.push(s) },
  };
};

describe('unstuck-relay CLI', () => {
  it('refuses to start without keys or open mode, naming both variables', async () => {
    const o = io();
    expect(await main([], {}, o)).toBe(2);
    expect(o.out.join('')).toMatch(/UNSTUCK_AGENT_KEYS.*UNSTUCK_RELAY_OPEN|UNSTUCK_RELAY_OPEN.*UNSTUCK_AGENT_KEYS/s);
  });

  it('open mode warns at start and on every agent connection', async () => {
    const o = io();
    const r = await main(['--port', '0', '--host', '127.0.0.1'], { UNSTUCK_RELAY_OPEN: '1' }, o);
    if (typeof r === 'number') throw new Error('did not start');
    expect(o.out.join('')).toContain('relay is OPEN: anyone can register sessions');
    const before = o.out.length;
    const ws = new WebSocket(`ws://127.0.0.1:${r.port}/agent/SESSIONOPEN_0000000000`, ['unstuck-relay.1']);
    await new Promise((res) => (ws.onopen = res));
    ws.close();
    expect(o.out.slice(before).join('')).toContain('relay is OPEN');
    await r.close();
  });

  it('starts with keys from UNSTUCK_AGENT_KEYS and PORT, and rejects bad flags', async () => {
    const o = io();
    const r = await main(['--host', '127.0.0.1'], { UNSTUCK_AGENT_KEYS: 'a, b', PORT: '0' }, o);
    if (typeof r === 'number') throw new Error('did not start');
    expect(o.out.join('')).toContain(`listening on http://127.0.0.1:${r.port}`);
    await r.close();
    expect(await main(['--nope'], { UNSTUCK_RELAY_OPEN: '1' }, io())).toBe(2);
    expect(await main(['--port', 'x'], { UNSTUCK_RELAY_OPEN: '1' }, io())).toBe(2);
  });

  it('binds 0.0.0.0 by default', async () => {
    const o = io();
    const r = await main(['--port', '0'], { UNSTUCK_AGENT_KEYS: 'k' }, o);
    if (typeof r === 'number') throw new Error('did not start');
    expect(o.out.join('')).toContain('listening on http://0.0.0.0:');
    await r.close();
  });

  it('UNSTUCK_TRUST_PROXY takes a hop count; UNSTUCK_HSTS=1 turns on HSTS', async () => {
    const o = io();
    const r = await main(['--port', '0', '--host', '127.0.0.1'], { UNSTUCK_AGENT_KEYS: 'k', UNSTUCK_TRUST_PROXY: '2', UNSTUCK_HSTS: '1' }, o);
    if (typeof r === 'number') throw new Error('did not start');
    expect((await fetch(`http://127.0.0.1:${r.port}/healthz`)).headers.get('strict-transport-security')).toBe('max-age=31536000');
    await r.close();
    expect(await main(['--port', '0'], { UNSTUCK_AGENT_KEYS: 'k', UNSTUCK_TRUST_PROXY: 'yes' }, io())).toBe(2);
  });

  it('desktop subcommands exit 2 without UNSTUCK_DATA_DIR', async () => {
    const o = io();
    expect(await main(['desktop', 'add', 'Mac'], {}, o)).toBe(2);
    expect(o.out.join('')).toContain('set UNSTUCK_DATA_DIR to use desktops');
  });

  it('desktop add, list, and remove work via CLI and format pairing output', async () => {
    const dir = tmpDir();
    const o1 = io();
    expect(await main(['desktop', 'add', 'Work Mac'], { UNSTUCK_DATA_DIR: dir, UNSTUCK_PUBLIC_URL: 'https://relay.example.com' }, o1)).toBe(0);
    const printed = o1.stdoutOut.join('');
    expect(printed).toMatch(/^Relay: https:\/\/relay\.example\.com\nPairing code: [ABCDEFGHJKLMNPQRSTUVWXYZ]{8} \(valid 10 minutes\)\n$/);
    const code = printed.match(/Pairing code: ([A-Z]{8})/)![1]!;

    // Default ws://host:port when UNSTUCK_PUBLIC_URL is unset
    const oDefault = io();
    expect(await main(['desktop', 'add', 'Local', '--host', '127.0.0.1', '--port', '9999'], { UNSTUCK_DATA_DIR: dir }, oDefault)).toBe(0);
    expect(oDefault.stdoutOut.join('')).toContain('Relay: ws://127.0.0.1:9999\n');

    // List before pairing is empty
    const oListEmpty = io();
    expect(await main(['desktop', 'list'], { UNSTUCK_DATA_DIR: dir }, oListEmpty)).toBe(0);
    expect(oListEmpty.stdoutOut.join('')).toContain('No paired desktops');

    // Start relay with UNSTUCK_DATA_DIR and pair via HTTP, then list & remove via CLI
    const oSrv = io();
    const r = await main(['--port', '0', '--host', '127.0.0.1'], { UNSTUCK_DATA_DIR: dir, UNSTUCK_AGENT_KEYS: 'ci:my-secret' }, oSrv);
    if (typeof r === 'number') throw new Error('did not start');
    try {
      const pub = (await createDesktopEphemeralKey()).publicKey;
      const pairRes = await fetch(`http://127.0.0.1:${r.port}/v1/desktop/pair`, {
        method: 'POST',
        body: JSON.stringify({ code, publicKey: pub }),
      });
      expect(pairRes.status).toBe(200);
      const desktopsRes = await fetch(`http://127.0.0.1:${r.port}/v1/desktops`, {
        headers: { authorization: 'Bearer my-secret' },
      });
      expect(desktopsRes.status).toBe(200);
      expect(await desktopsRes.json()).toMatchObject([{ name: 'Work Mac', online: false }]);
    } finally {
      await r.close();
    }

    const oList = io();
    expect(await main(['desktop', 'list'], { UNSTUCK_DATA_DIR: dir }, oList)).toBe(0);
    expect(oList.stdoutOut.join('')).toContain('Work Mac');

    const oRm = io();
    expect(await main(['desktop', 'remove', 'Work Mac'], { UNSTUCK_DATA_DIR: dir }, oRm)).toBe(0);
    expect(oRm.stdoutOut.join('')).toContain('Removed Work Mac');

    const oRmMissing = io();
    expect(await main(['desktop', 'remove', 'Work Mac'], { UNSTUCK_DATA_DIR: dir }, oRmMissing)).toBe(1);

    // Invalid subcommand / missing arg / bad flag
    expect(await main(['desktop', 'add'], { UNSTUCK_DATA_DIR: dir }, io())).toBe(2);
    expect(await main(['desktop', 'add', '--nope'], { UNSTUCK_DATA_DIR: dir }, io())).toBe(2);
    expect(await main(['desktop', 'remove'], { UNSTUCK_DATA_DIR: dir }, io())).toBe(2);
    expect(await main(['desktop', 'wat'], { UNSTUCK_DATA_DIR: dir }, io())).toBe(2);
  });

  it('open mode refuses desktop agent API with 403 desktops need UNSTUCK_AGENT_KEYS', async () => {
    const o = io();
    const r = await main(['--port', '0', '--host', '127.0.0.1'], { UNSTUCK_RELAY_OPEN: '1' }, o);
    if (typeof r === 'number') throw new Error('did not start');
    try {
      const res = await fetch(`http://127.0.0.1:${r.port}/v1/desktops`);
      expect(res.status).toBe(403);
      expect(await res.text()).toContain('desktops need UNSTUCK_AGENT_KEYS');
    } finally {
      await r.close();
    }
  });
});
