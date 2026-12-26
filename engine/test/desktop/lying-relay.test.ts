// A relay that lies, between a real agent and a real desktop: connectDesktopBridge, runDesktopHost (with a fake Chrome)
// and relay-node, with a proxy in front of relay-node that speaks relay protocol 2 and sees, changes, drops and adds
// whatever it likes. The proxy keeps everything that passes, as a dishonest relay could.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PassThrough } from 'node:stream';
import fs from 'node:fs';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { WebSocket, WebSocketServer } from 'ws';
import {
  DESKTOP_SUBPROTOCOL,
  createDesktopEphemeralKey,
  createKeyedController,
  desktopHandshakeAccept,
  deviceWords,
  exportDevicePublicKey,
  formatDeviceKey,
  keyedDesktopAccept,
  newDeviceKeyPair,
  parseHostToRelay,
  parseRelayToDesktopAgent,
  parseRelayToHost,
  tagFrame,
  untagFrame,
  type DesktopChannel,
  type HostToRelay,
  type KeyedContext,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import { connectDesktopBridge, type DesktopBridge, type DesktopBridgeError } from '@velmlabs/unstuck-core';
import { createDesktopApi, createNodeRelay, openDesktopStore, parseAgentKeys, type NodeRelay } from '@velmlabs/unstuck-relay';
import type { HostDevice, SidecarToApp } from '../../src/desktop/app-protocol';
import { runDesktopHost } from '../../src/desktop/host';
import { PipeCdp } from '../../src/desktop/pipe-cdp';
import { createDesktopProxy } from '../../src/desktop/proxy';

type AgentMessage = Extract<RelayToHost, { t: 'agent' }>;

const dec = new TextDecoder();
const enc = new TextEncoder();
const KEY = new Uint8Array(32).map((_, i) => (i * 37 + 11) & 255);
/** What a relay without the key can do at best: guess. */
const GUESS = new Uint8Array(32).fill(1);
const ID = 'ab2c3d4e';
const LINE = formatDeviceKey(ID, KEY);
const DEVICE: HostDevice = { id: ID, name: 'Posting agent', kind: 'agent', key: Buffer.from(KEY).toString('base64url') };
const ALWAYS = [{ keyId: `device:${ID}`, profileId: 'agent' }];
/** In every command and every answer, so that a copy of either is easy to find. */
const SECRET = 'account-4711-balance';

/* ---------------------------------------------- the relay that lies ---------------------------------------------- */

/** Each lie gets what is about to be passed on and returns what goes on instead; null drops it. */
interface Lies {
  request?(body: Record<string, unknown>): object;
  answer?(body: Record<string, any>): object;
  toDesktop?(msg: AgentMessage): AgentMessage | Promise<AgentMessage>;
  fromDesktop?(msg: HostToRelay): HostToRelay | null;
  /** One frame of a session, without its tag, and where it goes. */
  frame?(to: 'desktop' | 'agent', chunk: Uint8Array): Uint8Array[] | Promise<Uint8Array[]>;
  /** The protocol version the agent is told, whatever it offered. */
  agentProtocol?: string;
}

async function startLyingRelay() {
  const lies: Lies = {};
  /** Everything a relay gets to see: requests with their headers, answers, messages and frames. */
  const seen: Buffer[] = [];
  const see = (data: string | Uint8Array) => void seen.push(Buffer.from(data as Uint8Array));
  const desktopSaid: HostToRelay[] = [];
  const agentMessages: AgentMessage[] = [];
  const frames: { to: 'desktop' | 'agent'; channel: number; chunk: Uint8Array }[] = [];
  /** What the proxy did not understand. It must know the protocol, or its lies are not the ones it means to tell. */
  const faults: string[] = [];
  let hostSocket: WebSocket | null = null;
  let hostSockets = 0;
  let agentSocket: WebSocket | null = null;
  let agentSockets = 0;
  let target = 0;

  const sendFrames = (ws: WebSocket, chunks: Uint8Array[], channel?: number) => {
    for (const c of chunks) if (ws.readyState === ws.OPEN) ws.send(channel === undefined ? c : tagFrame(channel, c));
  };

  /** A message or tagged frame on the desktop's socket, on its way `to` the desktop or from it. */
  const passHost = async (to: 'desktop' | 'agent', data: Buffer, isBinary: boolean, out: WebSocket) => {
    see(data);
    if (isBinary) {
      const frame = untagFrame(new Uint8Array(data));
      if (!frame) return void faults.push('a frame without a tag');
      const chunk = frame.chunk.slice();
      frames.push({ to, channel: frame.channel, chunk });
      return sendFrames(out, (await lies.frame?.(to, chunk)) ?? [chunk], frame.channel);
    }
    const text = data.toString();
    if (to === 'desktop') {
      let msg = parseRelayToHost(text);
      if (!msg) return void faults.push(text);
      if (msg.t === 'agent') {
        agentMessages.push(msg);
        msg = (await lies.toDesktop?.(msg)) ?? msg;
      }
      return out.send(JSON.stringify(msg));
    }
    const msg = parseHostToRelay(text);
    if (!msg) return void faults.push(text);
    if (msg.t !== 'pong') desktopSaid.push(msg);
    const next = lies.fromDesktop ? lies.fromDesktop(msg) : msg;
    if (next) out.send(JSON.stringify(next));
  };

  const passAgent = async (to: 'relay' | 'agent', data: Buffer, isBinary: boolean, out: WebSocket) => {
    see(data);
    if (!isBinary && (to === 'relay' || !parseRelayToDesktopAgent(data.toString()))) faults.push(data.toString());
    if (out.readyState === out.OPEN) out.send(data, { binary: isBinary });
  };

  const server = http.createServer(async (req, res) => {
    const chunks: Buffer[] = [];
    for await (const c of req) chunks.push(c as Buffer);
    see(`${req.method} ${req.url}\n${req.rawHeaders.join('\n')}\n`);
    see(Buffer.concat(chunks));
    const connecting = req.url!.endsWith('/connect');
    let body = Buffer.concat(chunks).toString();
    if (connecting && lies.request) body = JSON.stringify(lies.request(JSON.parse(body)));
    const real = await fetch(`http://127.0.0.1:${target}${req.url}`, {
      method: req.method!,
      headers: { authorization: req.headers.authorization ?? '', 'content-type': 'application/json' },
      ...(req.method === 'POST' ? { body } : {}),
    });
    let answer = await real.text();
    see(answer);
    if (connecting && lies.answer) answer = JSON.stringify(lies.answer(JSON.parse(answer)));
    res.writeHead(real.status, { 'content-type': 'application/json' }).end(answer);
  });

  const wss = new WebSocketServer({ noServer: true, handleProtocols: (_offered, req) => (req as { chosen?: string }).chosen ?? false });
  server.on('upgrade', (req, socket, head) => {
    see(`${req.url}\n${req.rawHeaders.join('\n')}\n`);
    const isHost = req.url === '/v1/desktop/host';
    if (!isHost) agentSockets++;
    const real = new WebSocket(`ws://127.0.0.1:${target}${req.url}`, req.headers['sec-websocket-protocol']!.split(',').map((p) => p.trim()));
    // What the relay says before our side is open must not be lost.
    const early: [Buffer, boolean][] = [];
    real.on('message', (d: Buffer, b) => void early.push([d, b]));
    real.on('error', () => socket.destroy());
    real.on('open', () => {
      (req as { chosen?: string }).chosen = (!isHost && lies.agentProtocol) || real.protocol;
      wss.handleUpgrade(req, socket, head, (ws) => {
        if (isHost) {
          hostSocket = ws;
          hostSockets++;
        } else agentSocket = ws;
        // One queue a direction: a lie may take a while, and what follows it must not overtake it.
        const inOrder = (fn: (data: Buffer, isBinary: boolean) => Promise<void>) => {
          let queue = Promise.resolve();
          return (d: Buffer, b: boolean) => void (queue = queue.then(() => fn(d, b)).catch((e) => void faults.push(String(e))));
        };
        const toUs = inOrder((d, b) => (isHost ? passHost('desktop', d, b, ws) : passAgent('agent', d, b, ws)));
        real.removeAllListeners('message');
        for (const [d, b] of early) toUs(d, b);
        real.on('message', toUs);
        ws.on('message', inOrder((d, b) => (isHost ? passHost('agent', d, b, real) : passAgent('relay', d, b, real))));
        ws.on('close', (code, reason) => real.close(code === 1005 || code === 1006 ? 1000 : code, reason));
        real.on('close', (code, reason) => ws.close(code === 1005 || code === 1006 ? 1000 : code, reason));
      });
    });
  });
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));

  return {
    lies, seen, desktopSaid, agentMessages, frames, faults,
    url: `127.0.0.1:${(server.address() as AddressInfo).port}`,
    forwardTo: (port: number) => void (target = port),
    hostSockets: () => hostSockets,
    agentSockets: () => agentSockets,
    /** Sent by the lying relay itself, not on behalf of anybody. */
    tellDesktop: (msg: RelayToHost) => hostSocket!.send(JSON.stringify(msg)),
    frameToDesktop: (channel: number, chunk: Uint8Array) => hostSocket!.send(tagFrame(channel, chunk)),
    frameToAgent: (chunk: Uint8Array) => agentSocket!.send(chunk),
    from: (to: 'desktop' | 'agent', channel?: number) => frames.filter((f) => f.to === to && (channel === undefined || f.channel === channel)).map((f) => f.chunk),
    close: async () => {
      for (const c of wss.clients) c.terminate();
      server.closeAllConnections();
      await new Promise((r) => server.close(r));
    },
  };
}
type LyingRelay = Awaited<ReturnType<typeof startLyingRelay>>;

/**
 * The strongest lie: the relay puts itself in the middle. To the agent it is the desktop, to the desktop it is the agent,
 * with keys of its own on both sides. `key`: the device key it uses, or null for the handshake without one.
 */
async function manInTheMiddle(relay: LyingRelay, key: Uint8Array | null) {
  const own = await newDeviceKeyPair();
  const ownPublic = await exportDevicePublicKey(own.publicKey);
  const controller = await createKeyedController();
  const ephemeral = await createDesktopEphemeralKey();
  const read: string[] = [];
  let desktopPublicKey = '';
  let agentPublicKey = '';
  let ctx!: KeyedContext;
  let accepted: Awaited<ReturnType<typeof keyedDesktopAccept>> | null = null;
  let toAgent: DesktopChannel | null = null;
  let toDesktop: DesktopChannel | null = null;
  let hello: Uint8Array | null = null;
  let ourConfirm: Uint8Array | null = null;
  let checked = key === null;

  relay.lies.answer = (body) => {
    desktopPublicKey = body.desktopPublicKey;
    return { ...body, desktopPublicKey: ownPublic };
  };
  relay.lies.toDesktop = (msg) => {
    agentPublicKey = msg.agentPublicKey;
    ctx = { sessionId: msg.sessionId, purpose: 'browser' };
    return { ...msg, agentPublicKey: key ? controller.publicKey : ephemeral.publicKey };
  };
  /** Reads a frame on one side and writes it again for the other. */
  const relayed = async (chunk: Uint8Array, from: DesktopChannel, to: DesktopChannel) => {
    const plain = await from.open(chunk);
    if (!(plain instanceof Uint8Array)) return [];
    read.push(dec.decode(plain));
    return to.seal(plain);
  };
  relay.lies.frame = async (to, chunk) => {
    if (to === 'agent' && !hello) {
      hello = chunk;
      if (key) {
        accepted = await keyedDesktopAccept({ desktopPrivateKey: own.privateKey, desktopPublicKey: ownPublic, controllerPublicKey: agentPublicKey, ctx });
        return [accepted.hello];
      }
      const agentSide = await desktopHandshakeAccept(own.privateKey, agentPublicKey, ctx.sessionId);
      toAgent = agentSide.channel;
      toDesktop = await ephemeral.finish(desktopPublicKey, ctx.sessionId, hello);
      return [agentSide.hello];
    }
    if (to === 'desktop' && key && !toDesktop) {
      const found = await accepted!.identify(chunk, [{ id: ID, key }]);
      toAgent = found?.channel ?? null;
      ourConfirm = found?.confirm ?? null;
      const ours = await controller.finish({ desktopPublicKey, hello: hello!, deviceKey: key, ctx });
      toDesktop = ours.channel;
      return [ours.confirm];
    }
    if (to === 'agent' && !checked) {
      checked = true;
      await toDesktop!.open(chunk); // the desktop's confirmation: only to count it
      return [ourConfirm!];
    }
    return to === 'desktop' ? relayed(chunk, toAgent!, toDesktop!) : relayed(chunk, toDesktop!, toAgent!);
  };
  return { read };
}

/* ------------------------------------------------- both ends ------------------------------------------------- */

let root: string;
let relay: LyingRelay;
let real: NodeRelay;
let desktopKeys: CryptoKeyPair;
let desktopToken: string;
let clockAhead = 0;
const cleanup: (() => unknown)[] = [];

beforeEach(async () => {
  clockAhead = 0;
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-lying-relay-'));
  fs.writeFileSync(path.join(root, 'index.html'), '');
  relay = await startLyingRelay();
  const store = openDesktopStore(path.join(root, 'relay'));
  const now = () => Date.now() + clockAhead;
  real = await createNodeRelay({
    port: 0, host: '127.0.0.1', viewerDir: root, now,
    authorize: () => Promise.resolve({ ok: false, status: 403, error: 'takeovers are not part of this' }),
    desktops: createDesktopApi({ store, agentKeys: parseAgentKeys('bot:agent-key'), publicUrl: `http://${relay.url}`, now }),
  });
  relay.forwardTo(real.port);
  desktopKeys = (await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits'])) as CryptoKeyPair;
  const { code } = store.add('Work Mac');
  desktopToken = store.pair(code, await exportDevicePublicKey(desktopKeys.publicKey))!.token;
});

afterEach(async () => {
  for (const fn of cleanup.splice(0).reverse()) await fn();
  await relay.close();
  await real.close();
  fs.rmSync(root, { recursive: true, force: true });
  expect(relay.faults).toEqual([]);
});

/** The desktop app's engine with a Chrome that answers every command. */
async function startDesktop(start: Record<string, unknown> = {}) {
  const told: SidecarToApp[] = [];
  const commands: string[] = [];
  let launches = 0;
  const stdin = new PassThrough();
  const stdout = {
    write: (s: string) => (told.push(...s.split('\n').filter(Boolean).map((l) => JSON.parse(l))), true),
  } as unknown as NodeJS.WritableStream;

  const launchChrome = async () => {
    launches++;
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    let rest = '';
    toChrome.on('data', (chunk: Buffer) => {
      const parts = (rest + chunk.toString()).split('\0');
      rest = parts.pop()!;
      for (const { id, params } of parts.map((p) => JSON.parse(p))) {
        if (params?.url) commands.push(params.url);
        fromChrome.write(`${JSON.stringify({ id, result: { targetId: `${SECRET} for ${params?.url}` } })}\0`);
      }
    });
    return { cdp: new PipeCdp(toChrome, fromChrome), pid: 1, close: async () => void fromChrome.end() };
  };

  const done = runDesktopHost({ stdin, stdout, stderr: { write: () => true } }, {
    findBrowser: () => ({ path: '/fake/chrome', kind: 'chrome' }),
    launchChrome,
    createProxy: (o) => {
      const proxy = createDesktopProxy({ ...o, lookup: async () => [{ address: '93.184.216.34' }] });
      proxy.prepare = async () => {}; // sets up the pages of a real Chrome
      return proxy;
    },
    attachGuard: () => ({ done: () => {}, cantSolve: () => {}, dispose: () => {} }),
  });
  const app = (msg: object) => void stdin.write(`${JSON.stringify(msg)}\n`);
  let quitting: Promise<unknown> | undefined;
  const quit = () => (quitting ??= (app({ t: 'quit' }), done));
  cleanup.push(quit);
  app({
    t: 'start', relayUrl: `ws://${relay.url}`, desktopToken,
    privateKeyJwk: await crypto.subtle.exportKey('jwk', desktopKeys.privateKey),
    profilesDir: path.join(root, 'profiles'), downloadsDir: root,
    allowPrivate: false, askEveryConnect: false, allowedKeys: ALWAYS, devices: [DEVICE], onlyKeyed: false, ...start,
  });
  await vi.waitFor(() => expect(told).toContainEqual({ t: 'status', state: 'ready' }));

  const asked = () => told.flatMap((m) => (m.t === 'approve_request' ? [m] : []));
  return {
    told, commands, app, quit, asked,
    launches: () => launches,
    /** The person was not bothered and Chrome never started. */
    untouched() {
      expect(asked()).toEqual([]);
      expect(launches).toBe(0);
      expect(told.filter((m) => m.t === 'device_used')).toEqual([]);
    },
  };
}

function connect(over: { deviceKey?: string | undefined; connectTimeoutMs?: number } = {}): Promise<DesktopBridge> {
  return connectDesktopBridge({ apiBase: `http://${relay.url}`, apiPathPrefix: '/v1/desktops', token: 'agent-key', deviceKey: LINE, ...over });
}

/** An agent that must not get in: what it is told. */
const refused = (over?: Parameters<typeof connect>[0]): Promise<string> =>
  connect(over).then(
    async (b) => (await b.close(), 'connected'),
    (e: DesktopBridgeError) => e.code ?? String(e),
  );

/** An open connection with what came back and why it ended. */
async function openAgent(over?: Parameters<typeof connect>[0]) {
  const bridge = await connect(over);
  cleanup.push(() => bridge.close());
  const answers: any[] = [];
  const ended: (string | undefined)[] = [];
  bridge.onCdpMessage((m) => void answers.push(JSON.parse(m)));
  bridge.onClose((code) => void ended.push(code));
  let id = 0;
  return {
    bridge, answers, ended,
    send: (url: string) => bridge.sendCdp(JSON.stringify({ id: ++id, method: 'Target.createTarget', params: { url } })),
    /** One command, answered. */
    async call(url: string) {
      this.send(url);
      const mine = id;
      await vi.waitFor(() => expect(answers).toContainEqual({ id: mine, result: { targetId: `${SECRET} for ${url}` } }));
    },
  };
}

const urlOf = (name: string) => `https://bank.example/${SECRET}/${name}`;
const settle = () => new Promise((r) => setTimeout(r, 60));
const desktopEnds = (error: string) => vi.waitFor(() => expect(relay.desktopSaid).toContainEqual(expect.objectContaining({ t: 'end', error })));

/* ------------------------------------------------- looking for a leak ------------------------------------------------- */

/** The ways a secret can be written down: raw, hex and Base64, the last from each of the three places it can start at. */
function formsOf(secret: Uint8Array): Buffer[] {
  const raw = Buffer.from(secret);
  const texts = [raw.toString('hex'), raw.toString('hex').toUpperCase()];
  for (let before = 0; before < 3; before++) {
    const padded = Buffer.concat([Buffer.alloc(before), raw]);
    // Only the characters that hold nothing but the secret.
    const [from, to] = [Math.ceil((before * 8) / 6), Math.floor((padded.length * 8) / 6)];
    texts.push(padded.toString('base64').slice(from, to), padded.toString('base64url').slice(from, to));
  }
  return [raw, ...texts.map((t) => Buffer.from(t))];
}

const found = (seen: Buffer[], secret: Uint8Array | string): boolean => {
  const all = Buffer.concat(seen);
  return formsOf(typeof secret === 'string' ? enc.encode(secret) : secret).some((f) => all.includes(f));
};

/** Neither the key, its id, the four words nor any command or answer passed the relay in a form it can read. */
async function nothingLeaked() {
  const words = await deviceWords(KEY);
  const secrets = { key: KEY, id: ID, line: 'udk_', words, spaced: words.replaceAll('-', ' '), traffic: SECRET };
  for (const [name, secret] of Object.entries(secrets)) expect(found(relay.seen, secret), name).toBe(false);
}

/* ------------------------------------------------- the tests ------------------------------------------------- */

it('a keyed agent works through an honest relay', async () => {
  const desktop = await startDesktop({ allowedKeys: [] });
  const opening = openAgent();
  await vi.waitFor(() => expect(desktop.asked()).toHaveLength(1));
  expect(desktop.asked()[0]).toMatchObject({ keyName: 'Posting agent', keyed: true, deviceId: ID });
  expect(desktop.launches()).toBe(0);
  desktop.app({ t: 'approve', sessionId: desktop.asked()[0]!.sessionId, decision: 'once' });

  const agent = await opening;
  expect(agent.bridge).toMatchObject({ keyed: true, words: await deviceWords(KEY) });
  await agent.call(urlOf('one'));
  expect(desktop.commands).toEqual([urlOf('one')]);
  await nothingLeaked();
});

describe('swapping keys', () => {
  it('swapping the keys on both sides ends the attempt on both sides', async () => {
    const desktop = await startDesktop();
    const { read } = await manInTheMiddle(relay, GUESS);
    // The desktop's refusal is kept from the agent, which gets its own message back as "the desktop's" instead.
    relay.lies.fromDesktop = (msg) => {
      if (msg.t !== 'end') return msg;
      relay.frameToAgent(relay.from('desktop')[0]!);
      return null;
    };
    expect(await refused()).toBe('device_key_not_accepted');
    await desktopEnds('device_key_not_accepted');
    desktop.untouched();
    expect(read).toEqual([]);
    await nothingLeaked();
  });

  it.each<[string, () => Promise<void>]>([
    ['the desktop\'s own key', async () => {
      const other = await exportDevicePublicKey((await newDeviceKeyPair()).publicKey);
      relay.lies.answer = (body) => ({ ...body, desktopPublicKey: other });
    }],
    ['the desktop\'s fresh key', async () => {
      const other = await newDeviceKeyPair();
      const { hello } = await desktopHandshakeAccept(other.privateKey, await exportDevicePublicKey(other.publicKey), 's');
      relay.lies.frame = (to, chunk) => [to === 'agent' ? hello : chunk];
    }],
    ['the agent\'s key', async () => {
      const { publicKey } = await createKeyedController();
      relay.lies.toDesktop = (msg) => ({ ...msg, agentPublicKey: publicKey });
    }],
    ['the profile the agent asked for', async () => {
      relay.lies.toDesktop = (msg) => ({ ...msg, profile: 'Agent' });
    }],
    ['the session', async () => {
      relay.lies.answer = (body) => ({ ...body, sessionId: 'another' });
    }],
  ])('changing only %s ends it too', async (_what, lie) => {
    const desktop = await startDesktop();
    await lie();
    expect(await refused()).toBe('device_key_not_accepted');
    await desktopEnds('device_key_not_accepted');
    desktop.untouched();
    await nothingLeaked();
  });

  // The two below prove that the relay in the middle is a real one: with the key it gets in, and without keys it does too.
  it('the same relay would read everything if it had the key', async () => {
    const desktop = await startDesktop();
    const { read } = await manInTheMiddle(relay, KEY);
    const agent = await openAgent();
    await agent.call(urlOf('one'));
    expect(desktop.commands).toEqual([urlOf('one')]);
    expect(read.join('\n')).toContain(urlOf('one'));
  });

  it('and it does read a connection without a device key', async () => {
    const desktop = await startDesktop({ allowedKeys: [] });
    const { read } = await manInTheMiddle(relay, null);
    const opening = openAgent({ deviceKey: undefined });
    await vi.waitFor(() => expect(desktop.asked()).toHaveLength(1));
    desktop.app({ t: 'approve', sessionId: desktop.asked()[0]!.sessionId, decision: 'once' });
    await (await opening).call(urlOf('one'));
    expect(read.join('\n')).toContain(urlOf('one'));
  });
});

describe('starting a session', () => {
  const CHANNEL = 900;
  const forged = (over: Partial<AgentMessage>): AgentMessage => ({
    t: 'agent', sessionId: 'ds_forged', keyId: `device:${ID}`, keyName: DEVICE.name, keyHint: ID, credential: 'c',
    agentPublicKey: '', keyed: true, purpose: 'browser', channel: CHANNEL, ...over,
  });
  const helloOn = (channel: number) =>
    vi.waitFor(() => {
      const [hello] = relay.from('agent', channel);
      expect(hello).toBeDefined();
      return hello!;
    });

  it('starting a session without the key ends it, and the person is not asked', async () => {
    const desktop = await startDesktop();
    const controller = await createKeyedController();
    relay.tellDesktop(forged({ agentPublicKey: controller.publicKey }));
    const { confirm } = await controller.finish({
      desktopPublicKey: await exportDevicePublicKey(desktopKeys.publicKey), hello: await helloOn(CHANNEL), deviceKey: GUESS,
      ctx: { sessionId: 'ds_forged', purpose: 'browser' },
    });
    relay.frameToDesktop(CHANNEL, confirm);
    await vi.waitFor(() => expect(relay.desktopSaid.at(-1)).toEqual({ t: 'end', sessionId: 'ds_forged', error: 'device_key_not_accepted' }));
    desktop.untouched();

    // An agent with a wrong key fares no better, and hears why.
    expect(await refused({ deviceKey: formatDeviceKey(ID, GUESS) })).toBe('device_key_not_accepted');
    const { sessionId } = relay.agentMessages.at(-1)!;
    expect(relay.desktopSaid.at(-1)).toEqual({ t: 'end', sessionId, error: 'device_key_not_accepted' });
    desktop.untouched();

    // The desktop is fine: the right key gets in.
    await (await openAgent()).call(urlOf('one'));
    await nothingLeaked();
  });

  it('playing back a recorded session gets nowhere, also after the desktop started again', async () => {
    const first = await startDesktop();
    const agent = await openAgent();
    await agent.call(urlOf('one'));
    await agent.bridge.close();
    const [request] = relay.agentMessages;
    const [proof] = relay.from('desktop'); // what let the agent in

    clockAhead = 31_000; // the relay waits 30 s for an agent that dropped
    relay.tellDesktop({ t: 'agent_gone', sessionId: request!.sessionId, reason: 'left' });
    relay.tellDesktop(request!);
    await vi.waitFor(() =>
      expect(relay.desktopSaid.at(-1)).toEqual({ t: 'refuse', sessionId: request!.sessionId, error: 'desktop_denied', detail: 'agent key already used' }));
    expect(first.commands).toEqual([urlOf('one')]);
    await first.quit();

    const second = await startDesktop();
    const before = relay.from('agent', request!.channel).length;
    relay.tellDesktop(request!);
    await vi.waitFor(() => expect(relay.from('agent', request!.channel)).toHaveLength(before + 1));
    relay.frameToDesktop(request!.channel!, proof!);
    await vi.waitFor(() =>
      expect(relay.desktopSaid.at(-1)).toEqual({ t: 'end', sessionId: request!.sessionId, error: 'device_key_not_accepted' }));
    second.untouched();
    expect(second.commands).toEqual([]);
    await nothingLeaked();
  });
});

describe('changing, repeating, dropping or reordering a later frame ends only that session', () => {
  /** What becomes of the frames after `first`, which passed untouched. */
  const tricks: Record<string, (first: Uint8Array) => (chunk: Uint8Array) => Uint8Array[]> = {
    change: () => (chunk) => [chunk.map((b, i) => (i === chunk.length - 1 ? b ^ 1 : b))],
    repeat: (first) => (chunk) => [first, chunk],
    drop: () => {
      let dropped = false;
      return (chunk) => (dropped ? [chunk] : ((dropped = true), []));
    },
    reorder: () => {
      let held: Uint8Array | null = null;
      return (chunk) => {
        if (held) return [chunk, held];
        held = chunk;
        return [];
      };
    },
  };
  const cases = Object.keys(tricks).flatMap((trick) => (['desktop', 'agent'] as const).map((to) => [trick, to] as const));

  it.each(cases)('%s, on the way to the %s', async (trick, to) => {
    const desktop = await startDesktop();
    const agent = await openAgent();
    await agent.call(urlOf('one'));

    const play = tricks[trick]!(relay.from(to).at(-1)!);
    relay.lies.frame = (way, chunk) => (way === to ? play(chunk) : [chunk]);
    agent.send(urlOf('two'));
    agent.send(urlOf('three'));

    if (to === 'desktop') {
      // The desktop notices, and says so.
      await desktopEnds('desktop_stopped');
      await vi.waitFor(() => expect(agent.ended).toEqual(['desktop_stopped']));
      await settle();
      expect(desktop.commands).toEqual([urlOf('one')]);
    } else {
      // The agent notices, and leaves.
      await vi.waitFor(() => expect(agent.ended).toEqual(['desktop_offline']));
      await settle();
      expect(relay.desktopSaid.filter((m) => m.t === 'end')).toEqual([]);
    }
    expect(agent.answers).toHaveLength(1);
    await nothingLeaked();

    // Only that session: the desktop kept its connection, and the next agent works.
    delete relay.lies.frame;
    clockAhead = 31_000; // the relay waits 30 s for an agent that dropped
    const next = await openAgent();
    if (to === 'agent') expect(desktop.told).toContainEqual(expect.objectContaining({ t: 'activity', text: 'Posting agent disconnected' }));
    await next.call(urlOf('four'));
    expect(desktop.commands.at(-1)).toBe(urlOf('four'));
    expect(relay.hostSockets()).toBe(1);
    await nothingLeaked();
  });
});

describe('turning keyed into unkeyed fails; nothing is sent in the old format', () => {
  it('when the desktop is told that the agent has no key', async () => {
    const desktop = await startDesktop();
    relay.lies.request = ({ agentPublicKey }) => ({ agentPublicKey });
    const outcome = refused();
    // For the desktop it is an unkeyed agent: "always allow" for the device does not count, and the person sees that.
    await vi.waitFor(() => expect(desktop.asked()).toHaveLength(1));
    expect(desktop.asked()[0]).toMatchObject({ keyed: false, keyName: 'bot' });
    expect(desktop.launches()).toBe(0);
    desktop.app({ t: 'approve', sessionId: desktop.asked()[0]!.sessionId, decision: 'once' });

    // Even then: the agent sends its proof of the key, which the old channel can't open, and nothing else.
    expect(await outcome).toBe('desktop_stopped');
    await desktopEnds('desktop_stopped');
    expect(relay.from('desktop')).toHaveLength(1);
    expect(desktop.commands).toEqual([]);
    await nothingLeaked();
  });

  it('when the desktop only accepts agents with a device key', async () => {
    const desktop = await startDesktop({ onlyKeyed: true });
    relay.lies.toDesktop = (msg) => ({ ...msg, keyed: false });
    expect(await refused()).toBe('desktop_denied');
    expect(relay.desktopSaid.at(-1)).toMatchObject({ t: 'refuse', detail: 'this desktop only accepts agents with a device key' });
    expect(relay.from('desktop')).toEqual([]);
    desktop.untouched();
    await nothingLeaked();
  });

  it('when the relay itself plays a desktop that knows no device keys', async () => {
    const desktop = await startDesktop();
    const own = await newDeviceKeyPair();
    let agentKey = '';
    let session = '';
    let old!: Awaited<ReturnType<typeof desktopHandshakeAccept>>;
    const opened: unknown[] = [];
    const ownPublic = await exportDevicePublicKey(own.publicKey);
    relay.lies.answer = (body) => ({ ...body, desktopPublicKey: ownPublic });
    relay.lies.toDesktop = (msg) => {
      agentKey = msg.agentPublicKey;
      session = msg.sessionId;
      return msg;
    };
    relay.lies.frame = async (to, chunk) => {
      if (to === 'agent') {
        old = await desktopHandshakeAccept(own.privateKey, agentKey, session);
        return [old.hello];
      }
      opened.push(await old.channel.open(chunk));
      for (const c of await old.channel.seal(enc.encode('{"k":"gate","state":"open"}'))) relay.frameToAgent(c);
      return [];
    };
    expect(await refused()).toBe('device_key_not_accepted');
    await settle();
    expect(opened).toEqual([null]); // one frame, and not one of the old format
    desktop.untouched();
    await nothingLeaked();
  });

  it.each<[string, Lies, string]>([
    ['does not say that it knows device keys', { answer: ({ protocol: _, ...body }) => body }, 'desktop_too_old'],
    ['answers with the old protocol', { agentProtocol: DESKTOP_SUBPROTOCOL }, 'desktop_offline'],
  ])('when the relay %s', async (_what, lie, code) => {
    const desktop = await startDesktop();
    Object.assign(relay.lies, lie);
    expect(await refused()).toBe(code);
    await settle();
    expect(relay.from('desktop')).toEqual([]);
    desktop.untouched();
  });
});

it('replacing a waiting keyed agent by one without a key does not get it the approval', async () => {
  const desktop = await startDesktop({ allowedKeys: [] });
  const outcome = refused();
  await vi.waitFor(() => expect(desktop.asked()).toHaveLength(1));
  const { sessionId } = desktop.asked()[0]!;

  const impostor = await createDesktopEphemeralKey();
  relay.tellDesktop({ t: 'agent_gone', sessionId, reason: 'left' });
  relay.tellDesktop({ ...relay.agentMessages[0]!, agentPublicKey: impostor.publicKey, keyed: false, channel: 901 });
  await vi.waitFor(() =>
    expect(relay.desktopSaid.at(-1)).toEqual({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'session id already used' }));
  desktop.app({ t: 'approve', sessionId, decision: 'once' }); // the person's answer to the question about the keyed agent
  expect(await outcome).toBe('desktop_denied');
  await settle();
  expect(relay.from('agent', 901)).toEqual([]);
  expect(desktop.asked()).toHaveLength(1);
  expect(desktop.launches()).toBe(0);
  await nothingLeaked();
});

it('the frames the relay saw contain neither the key, its id nor the four words', async () => {
  await startDesktop();
  const agent = await openAgent();
  await agent.call(urlOf('one'));
  await agent.call(urlOf('two'));
  expect(relay.from('desktop').length).toBeGreaterThan(2);
  expect(relay.from('agent').length).toBeGreaterThan(4);
  await nothingLeaked();

  // The search does find them, in every form and wherever they start.
  const words = await deviceWords(KEY);
  for (const secret of [KEY, enc.encode(ID), enc.encode(words)]) {
    for (let before = 0; before < 3; before++) {
      const around = Buffer.concat([Buffer.alloc(before, 7), secret, Buffer.from('tail')]);
      for (const form of ['latin1', 'hex', 'base64', 'base64url'] as const) {
        const planted = form === 'latin1' ? around : Buffer.from(around.toString(form));
        expect(found([...relay.seen, planted], secret), `${form} ${before}`).toBe(true);
      }
    }
  }
});
