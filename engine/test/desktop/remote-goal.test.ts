// A goal from the SDK to a computer, over the real relay and the real engine host. Only Unstuck Desktop itself is played
// here: a few lines that answer `cu_in`. The relay passes everything along and must not be able to read a word of it.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { PassThrough } from 'node:stream';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { WebSocket } from 'ws';
import {
  DESKTOP_LIMITS,
  DESKTOP_SECRET_PREFIX,
  THIS_COMPUTER,
  desktopSubprotocol,
  exportDevicePublicKey,
  formatDeviceKey,
  parseControllerMessage,
  untagFrame,
  type ControllerMessage,
  type DesktopMessage,
} from '@velmlabs/unstuck-protocol';
import type { ComputerStatus, RemoteComputer } from '@velmlabs/unstuck-core';
import { createDesktopApi, createNodeRelay, openDesktopStore, parseAgentKeys, type NodeRelay } from '@velmlabs/unstuck-relay';
import { connectComputer } from '../../../sdk-ts/src/computer';
import type { HostDevice, SidecarToApp } from '../../src/desktop/app-protocol';
import { runDesktopHost } from '../../src/desktop/host';

const GOAL = 'Write a note about the marmalade';
const ACTIVITY = 'Opening the notebook';
const RESULT = 'The marmalade note is saved.';
const KEY = new Uint8Array(32).map((_, i) => (i * 37 + 11) & 255);
const DEVICE: HostDevice = { id: 'ab2c3d4e', name: 'Posting agent', kind: 'agent', key: Buffer.from(KEY).toString('base64url') };

type Said = DesktopMessage extends infer M ? (M extends unknown ? Omit<M, 'device'> : never) : never;

let root: string;
let relay: NodeRelay;
let told: SidecarToApp[];
let app: (msg: object) => void;
let computer: RemoteComputer;
/** What the relay gets to see: every request, message and frame, with the frames also without their tag. */
let seen: Buffer[];
/** The binary messages that went through a socket of `ws`: those of the desktop, and everything the relay sends on. */
let frames: number;
/** The address and the subprotocols of every WebSocket that the relay was asked for. */
let upgrades: string[][];
/** Moves the relay's clock. */
let clockAhead: number;
const cleanup: (() => unknown)[] = [];

beforeEach(async () => {
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-remote-goal-'));
  fs.writeFileSync(path.join(root, 'index.html'), '');
  cleanup.push(() => fs.rmSync(root, { recursive: true, force: true }));
  seen = [];
  frames = 0;
  upgrades = [];
  clockAhead = 0;
  // The relay sends on what it gets, so everything that reaches it is here, whoever sent it.
  const send = WebSocket.prototype.send;
  const watched = vi.spyOn(WebSocket.prototype, 'send').mockImplementation(function (this: WebSocket, data: any, ...rest: any[]) {
    seen.push(Buffer.from(data));
    const frame = typeof data === 'string' ? null : untagFrame(new Uint8Array(data));
    if (typeof data !== 'string') frames++;
    if (frame) seen.push(Buffer.from(frame.chunk));
    return (send as any).call(this, data, ...rest);
  });
  cleanup.push(() => watched.mockRestore());
  const emit = http.Server.prototype.emit;
  const asked = vi.spyOn(http.Server.prototype, 'emit').mockImplementation(function (this: http.Server, event: string, ...rest: any[]) {
    if (event === 'upgrade') {
      const { url, headers, rawHeaders } = rest[0] as http.IncomingMessage;
      upgrades.push([url!, headers['sec-websocket-protocol']!]);
      seen.push(Buffer.from(JSON.stringify([url, rawHeaders])));
    }
    return (emit as any).call(this, event, ...rest);
  });
  cleanup.push(() => asked.mockRestore());

  const store = openDesktopStore(path.join(root, 'relay'));
  const api = createDesktopApi({ store, agentKeys: parseAgentKeys('bot:agent-key') });
  relay = await createNodeRelay({
    port: 0, host: '127.0.0.1', viewerDir: root, desktops: api, now: () => Date.now() + clockAhead, sweepMs: 20,
    authorize: () => Promise.resolve({ ok: false, status: 403, error: 'takeovers are not part of this' }),
  });
  cleanup.push(() => relay.close());
  const keys = (await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits'])) as CryptoKeyPair;
  const { code } = store.add('Work Mac');
  const { token } = store.pair(code, await exportDevicePublicKey(keys.publicKey))!;

  told = [];
  const stdin = new PassThrough();
  const stdout = { write: (s: string) => (told.push(...s.split('\n').filter(Boolean).map((l) => JSON.parse(l))), true) } as unknown as NodeJS.WritableStream;
  const done = runDesktopHost({ stdin, stdout, stderr: { write: () => true } }, {
    findBrowser: () => ({ path: '/fake/chrome', kind: 'chrome' }),
    launchChrome: () => Promise.reject(new Error('computer use needs no browser')),
  });
  app = (msg) => void stdin.write(`${JSON.stringify(msg)}\n`);
  cleanup.push(() => (app({ t: 'quit' }), done));
  app({
    t: 'start', relayUrl: `ws://127.0.0.1:${relay.port}`, desktopToken: token,
    privateKeyJwk: await crypto.subtle.exportKey('jwk', keys.privateKey),
    profilesDir: path.join(root, 'profiles'), downloadsDir: root,
    allowPrivate: false, askEveryConnect: false, allowedKeys: [], devices: [DEVICE], onlyKeyed: true,
  });
  await vi.waitFor(() => expect(told).toContainEqual({ t: 'status', state: 'ready' }));
});

afterEach(async () => {
  for (const fn of cleanup.splice(0).reverse()) await fn();
});

const opened = () => told.flatMap((m) => (m.t === 'cu_open' ? [m] : []));
const say = (m: Said) => app({ t: 'cu_out', sessionId: opened().at(-1)!.sessionId, m: { device: THIS_COMPUTER, ...m } });
const ready: Said = { t: 'status', state: 'ready', paused: false, goal: null };
/** What the agent sent, in order. */
const asked = () => told.flatMap((m) => (m.t === 'cu_in' ? [parseControllerMessage(m.m)!] : []));
const nextAsked = <T extends ControllerMessage['t']>(t: T) =>
  vi.waitFor(() => {
    const last = asked().at(-1);
    expect(last?.t).toBe(t);
    return last as Extract<ControllerMessage, { t: T }>;
  });

async function connect(): Promise<void> {
  const before = opened().length;
  const connecting = connectComputer({
    relay: `ws://127.0.0.1:${relay.port}`, agentKey: 'agent-key', deviceKey: formatDeviceKey(DEVICE.id, KEY),
    fetch: (async (input: string, init?: RequestInit) => {
      seen.push(Buffer.from(JSON.stringify([input, init])));
      const answer = await fetch(input, init);
      seen.push(Buffer.from(await answer.clone().arrayBuffer()));
      return answer;
    }) as typeof fetch,
  }, {});
  await vi.waitFor(() => expect(opened()).toHaveLength(before + 1));
  say(ready);
  computer = await connecting;
  cleanup.push(() => computer.close());
}

it('a goal goes to the computer and its progress comes back, and the relay reads nothing of it', async () => {
  await connect();
  // The name is the one that the person gave the device at the desktop.
  expect(opened()).toEqual([{ t: 'cu_open', sessionId: expect.any(String), deviceId: DEVICE.id, kind: 'agent', name: DEVICE.name }]);

  const states: ComputerStatus[] = [];
  const activity: string[] = [];
  computer.onStatus((s) => states.push(s));
  const before = frames;
  const result = computer.goal(GOAL, { onActivity: (line) => activity.push(line.text) });
  const { id, goal } = await nextAsked('goal');
  expect(goal).toBe(GOAL);
  say({ t: 'status', state: 'working', paused: false, goal: { id, mine: true, text: GOAL } });
  say({ t: 'activity', goal: id, at: 1, text: ACTIVITY });
  say({ t: 'status', state: 'waiting', paused: false, goal: { id, mine: true, text: GOAL } });
  say({ t: 'result', goal: id, ok: true, confirmed: true, cancelled: false, text: RESULT, seconds: 4 });
  say(ready);

  expect(await result).toMatchObject({ ok: true, confirmed: true, cancelled: false, text: RESULT, seconds: 4 });
  await vi.waitFor(() => expect(states.map((s) => s.state)).toEqual(['working', 'waiting', 'ready']));
  expect(activity).toEqual([ACTIVITY]);

  const all = Buffer.concat(seen);
  // It did see the connection: the search below looks in the right place.
  expect(all.includes('agentPublicKey')).toBe(true);
  // The agent's WebSocket too: its address and what it asks for.
  expect(upgrades.filter(([url]) => url!.endsWith('/agent'))).toEqual([
    [expect.stringMatching(/^\/v1\/desktop\/[\w-]+\/agent$/), expect.stringMatching(new RegExp(`^${desktopSubprotocol(2)}, ?${DESKTOP_SECRET_PREFIX}[\\w-]+$`))],
  ]);
  // The goal, which the relay sent on, and the five messages of the desktop, sent by the desktop and then by the relay.
  expect(frames - before).toBe(1 + 2 * 5);
  const secret = [...GOAL.split(' '), ...ACTIVITY.split(' '), ...RESULT.split(' '), GOAL, DEVICE.name, 'working'].filter((w) => w.length > 4);
  for (const word of secret) {
    for (const form of ['utf8', 'base64', 'hex'] as const) {
      const shown = Buffer.from(word).toString(form).replace(/=+$/, '');
      expect(all.includes(form === 'base64' ? shown.slice(0, -1) : shown), `${word} as ${form}`).toBe(false);
    }
  }
});

it('a stop goes to the computer, and a goal ends as stopped', async () => {
  await connect();
  const result = computer.goal(GOAL);
  const { id } = await nextAsked('goal');
  say({ t: 'status', state: 'working', paused: false, goal: { id, mine: true, text: GOAL } });
  const stopped = computer.stop();
  expect(await nextAsked('stop')).toMatchObject({ id });
  say({ t: 'result', goal: id, ok: false, confirmed: false, cancelled: true, text: 'Stopped.', seconds: 1 });
  say(ready);
  expect(await result).toMatchObject({ ok: false, cancelled: true });
  await stopped;
});

it('what the agent missed comes with the next connection', async () => {
  await connect();
  const lost = computer.goal(GOAL).catch((e: Error) => e);
  const { id } = await nextAsked('goal');
  say({ t: 'status', state: 'waiting', paused: false, goal: { id, mine: true, text: GOAL } });
  await vi.waitFor(() => expect(computer.status().state).toBe('waiting'));
  computer.close();
  expect(await lost).toBeInstanceOf(Error);

  // The relay keeps the place of an agent that is gone for a while, in case it comes back.
  await vi.waitFor(() => {
    clockAhead += DESKTOP_LIMITS.graceMs;
    expect(told.at(-1)).toEqual({ t: 'cu_close', sessionId: opened()[0]!.sessionId });
  });
  await connect();
  say({ t: 'result', goal: id, ok: true, confirmed: true, cancelled: false, text: RESULT, seconds: 4 });
  await vi.waitFor(() => expect(computer.lastResult()).toMatchObject({ goal: id, text: RESULT }));
});

it('a device that was removed loses its connection', async () => {
  await connect();
  const lost = computer.goal(GOAL).catch((e: { code?: string }) => e.code);
  await nextAsked('goal');
  app({ t: 'devices', devices: [], onlyKeyed: true });
  expect(await lost).toBe('desktop_stopped');
});
