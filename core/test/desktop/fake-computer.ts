// A desktop with computer use behind a fake relay, for the tests of core, engine and sdk-ts: the real handshake and
// encryption over in-memory sockets. Unlike today's relay it lets several connections in at once.
import {
  THIS_COMPUTER,
  exportDevicePublicKey,
  formatDeviceKey,
  keyedDesktopAccept,
  newDeviceKeyPair,
  parseControllerMessage,
  parseDesktopPlaintext,
  type ControllerMessage,
  type CuState,
  type DesktopChannel,
  type DesktopError,
  type DesktopMessage,
  type DesktopPurpose,
} from '@velmlabs/unstuck-protocol';

const enc = new TextEncoder();
const dec = new TextDecoder();

export const KEY = new Uint8Array(32).fill(7);
export const KEY_LINE = formatDeviceKey('ab2c3d4e', KEY);
export const APPS = [
  { name: 'Notes', allowed: true, commands: false },
  { name: 'Terminal', allowed: false, commands: true },
];

type Told<T> = T extends unknown ? Omit<T, 'device'> : never;
export type Says = Told<DesktopMessage>;
type Status = Extract<Says, { t: 'status' }>;

export interface FakeSession {
  /** Sends a message as this computer; `device` can be replaced. */
  tell(m: Says & { device?: string }): void;
  /** Sends any plaintext. */
  plain(m: object): void;
  /** The relay ends the connection. */
  end(error?: DesktopError): void;
}

export interface FakeComputerOptions {
  /** What the desktop says once a connection is open, instead of its status. */
  onOpen?(session: FakeSession): void;
  /** Handles a message before the desktop does; `true` when that is all. */
  on?(m: ControllerMessage, session: FakeSession): boolean | void;
  /** The relay refuses the connection with this. */
  refuse?: DesktopError;
}

export async function fakeComputer(o: FakeComputerOptions = {}) {
  const keys = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(keys.publicKey);
  const accepts = new Map<string, Awaited<ReturnType<typeof keyedDesktopAccept>>>();
  const sessions: FakeSession[] = [];
  const received: ControllerMessage[] = [];
  const connects: Record<string, unknown>[] = [];
  let requests = 0;
  let status: Status = { t: 'status', state: 'ready', paused: false, goal: null };

  const everyone = (m: Says) => sessions.forEach((s) => s.tell(m));
  const become = (state: Status['state'], change: Partial<Status> = {}) => everyone((status = { ...status, state, ...change }));
  const finish = (r: Partial<Extract<Says, { t: 'result' }>> = {}) => {
    const goal = status.goal!.id;
    everyone({ t: 'result', goal, ok: true, confirmed: true, cancelled: false, text: 'Done.', seconds: 3, ...r });
    become('ready', { goal: null, paused: false });
  };

  const answer = (m: ControllerMessage, session: FakeSession) => {
    received.push(m);
    if (o.on?.(m, session)) return;
    if (m.t === 'apps') return session.tell({ t: 'apps', apps: APPS });
    if (m.t === 'goal') {
      if (status.goal) return session.tell({ t: 'refused', what: 'goal', id: m.id, error: 'busy' });
      return become('working', { goal: { id: m.id, mine: true, text: m.goal } });
    }
    if (m.t === 'approve' || m.t === 'answer') return;
    if (status.goal?.id !== m.id) return session.tell({ t: 'refused', what: m.t, id: m.id, error: 'too_late' });
    if (m.t === 'stop') finish({ ok: false, confirmed: false, cancelled: true, text: 'Stopped.' });
    else become(status.state, { paused: m.t === 'pause' });
  };

  const fetch = (async (input: unknown, init?: RequestInit) => {
    requests++;
    if (String(input).endsWith('/desktops')) return new Response(JSON.stringify([{ id: 'dsk_1', name: 'Work Mac', online: true }]));
    const body = JSON.parse(init!.body as string) as Record<string, unknown>;
    connects.push(body);
    const sessionId = `ds_${connects.length}`;
    accepts.set(sessionId, await keyedDesktopAccept({
      desktopPrivateKey: keys.privateKey,
      desktopPublicKey,
      controllerPublicKey: body.agentPublicKey as string,
      ctx: { sessionId, purpose: body.purpose as DesktopPurpose },
    }));
    return new Response(JSON.stringify({ relayUrl: 'wss://relay.example.test', sessionId, secret: sessionId, desktopPublicKey, protocol: 2 }));
  }) as typeof globalThis.fetch;

  class Socket {
    readyState = 0;
    binaryType = 'blob';
    onopen: ((ev: unknown) => void) | null = null;
    onmessage: ((ev: { data: unknown }) => void) | null = null;
    onclose: ((ev: { code: number; reason: string }) => void) | null = null;
    onerror: ((ev: unknown) => void) | null = null;
    readonly protocol: string;
    private channel: DesktopChannel | null = null;
    private incoming: Promise<unknown> = Promise.resolve();
    private outgoing: Promise<unknown> = Promise.resolve();
    private readonly accepted;
    private readonly session: FakeSession = {
      tell: (m) => this.session.plain({ k: 'cu', m: { device: THIS_COMPUTER, ...m } }),
      plain: (m) => {
        this.outgoing = this.outgoing.then(async () => {
          for (const c of await this.channel!.seal(enc.encode(JSON.stringify(m)))) this.deliver(c);
        });
      },
      end: (error = 'desktop_offline') => void this.outgoing.then(() => {
        this.deliver(JSON.stringify({ t: 'closed', error }));
      }),
    };

    constructor(_url: string, protocols: string[]) {
      this.protocol = protocols[0]!;
      this.accepted = accepts.get(protocols[1]!.replace(/^.*(?=ds_)/, ''))!;
      queueMicrotask(() => {
        this.readyState = 1;
        this.onopen?.({});
        if (o.refuse) return this.session.end(o.refuse);
        this.deliver('{"t":"ready"}');
        this.deliver(this.accepted.hello);
      });
    }

    private deliver(data: string | Uint8Array): void {
      if (this.readyState === 1) this.onmessage?.({ data: typeof data === 'string' ? data : data.slice().buffer });
    }

    private async hear(chunk: Uint8Array): Promise<void> {
      if (!this.channel) {
        const found = await this.accepted.identify(chunk, [{ id: 'ab2c3d4e', key: KEY }]);
        if (!found) return this.session.end('device_key_not_accepted');
        this.channel = found.channel;
        this.deliver(found.confirm);
        this.session.plain({ k: 'gate', state: 'open' });
        sessions.push(this.session);
        if (o.onOpen) o.onOpen(this.session);
        else this.session.tell(status);
        return;
      }
      const opened = await this.channel.open(chunk);
      if (!opened || opened === 'pending') return;
      const plain = parseDesktopPlaintext(dec.decode(opened));
      const m = plain?.k === 'cu' ? parseControllerMessage(plain.m) : null;
      if (m) answer(m, this.session);
    }

    send(data: Uint8Array): void {
      this.incoming = this.incoming.then(() => this.hear(data));
    }

    close(_code?: number, reason = ''): void {
      if (this.readyState === 3) return;
      this.readyState = 3;
      if (sessions.includes(this.session)) sessions.splice(sessions.indexOf(this.session), 1);
      this.onclose?.({ code: 1000, reason });
    }
  }

  return {
    fetch,
    WebSocketImpl: Socket as unknown as typeof WebSocket,
    /** Everything the controllers sent that is a valid message, in order. */
    received,
    /** The bodies of the connect requests. */
    connects,
    get requests() { return requests; },
    /** The open connections. */
    sessions,
    everyone,
    become,
    finish,
    activity: (text: string, at = 1) => everyone({ t: 'activity', goal: status.goal!.id, at, text }),
  };
}

export type FakeComputer = Awaited<ReturnType<typeof fakeComputer>>;
