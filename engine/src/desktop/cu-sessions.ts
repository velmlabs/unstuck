// Computer-use connections of devices with a key, beside the one browser session. The key is all it takes to get in:
// nobody is asked. Messages pass between the channel and the app unread. Only their envelope is checked here; what a
// device may send is decided in the app. Never put a message into a log line or an error.
import {
  keyedDesktopAccept,
  parseDesktopPlaintext,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type HostToRelay,
  type KeyedDevice,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import { serializeSidecarMessage, type HostDevice, type SidecarToApp } from './app-protocol';
import { KeyedAttempt } from './keyed-attempt';

/** The app drops a longer line without a word. */
export const CU_LINE_MAX_BYTES = 1024 * 1024;
/** How deep a message may nest. The app's JSON reader gives up at 128. */
export const CU_DEPTH_MAX = 100;
/** Connections at once, those still proving their key included. */
export const CU_SESSIONS_MAX = 4;

const enc = new TextEncoder();
const dec = new TextDecoder();

/** Who connected, as the desktop's own list has it. */
export type CuDevice = Pick<HostDevice, 'id' | 'kind' | 'name'>;
export type CuRequest = Extract<RelayToHost, { t: 'agent' }> & { channel: number };

interface Attempt {
  sessionId: string;
  /** Null until the hello is ready. */
  keyed: KeyedAttempt<CuDevice & KeyedDevice> | null;
}

interface Session {
  /** What the app calls it: ours, so the relay can't pass one device's messages off as another's. */
  id: string;
  /** What the relay calls it. */
  sessionId: string;
  channel: number;
  device: CuDevice;
  sealed: DesktopChannel;
  /** The controller was told that it may send, and the app that it is here. */
  open: boolean;
  /** Received so far of a message that is not complete. */
  pendingBytes: number;
  /** Everything given to `send` so far has left. Never rejects. */
  sending: Promise<void>;
}

/** The app's JSON reader takes it: no half of a surrogate pair in any text, and not nested too deep. */
function isReadable(v: unknown, depth: number): boolean {
  if (typeof v === 'string') return !/\p{Surrogate}/u.test(v);
  if (!v || typeof v !== 'object') return true;
  return depth > 0 && Object.entries(v).every(([key, value]) => isReadable(key, depth) && isReadable(value, depth - 1));
}

/** The sessions of one relay socket, by channel number. Make a new one for the next socket. */
export class CuSessions {
  private readonly attempts = new Map<number, Attempt>();
  private readonly sessions = new Map<number, Session>();
  /** Over for the app, but something sent before is still leaving on the channel. */
  private readonly leaving = new Map<number, Session>();

  constructor(private readonly o: {
    privateKey: CryptoKey;
    publicKey: string;
    /** The list as it is now. */
    devices(): readonly (CuDevice & KeyedDevice)[];
    /** Both do nothing once the socket is gone. */
    toRelay(msg: HostToRelay): void;
    sendChunk(channel: number, chunk: Uint8Array): void;
    toApp(msg: SidecarToApp): void;
    now(): number;
  }) {}

  /** The channel number is taken. */
  has(channel: number): boolean {
    return this.attempts.has(channel) || this.sessions.has(channel) || this.leaving.has(channel);
  }

  /** The relay's id of a session is taken. */
  hasRelayId(sessionId: string): boolean {
    return [this.attempts, this.sessions, this.leaving].some((m) => [...m.values()].some((x) => x.sessionId === sessionId));
  }

  /** A request from the relay, its channel number and session id not taken: finds out whose key it is, and lets that device in. */
  async connect(req: CuRequest): Promise<void> {
    const { sessionId, channel, profile } = req;
    if (this.attempts.size + this.sessions.size >= CU_SESSIONS_MAX) {
      this.o.toRelay({ t: 'refuse', sessionId, error: 'desktop_busy' });
      return;
    }
    const mine: Attempt = { sessionId, keyed: null };
    this.attempts.set(channel, mine);
    const accepted = await keyedDesktopAccept({
      desktopPrivateKey: this.o.privateKey,
      desktopPublicKey: this.o.publicKey,
      controllerPublicKey: req.agentPublicKey,
      ctx: { sessionId, purpose: 'computer-use', ...(profile !== undefined ? { profile } : {}) },
    }).catch(() => null);
    if (this.attempts.get(channel) !== mine) return;
    if (!accepted) {
      this.attempts.delete(channel);
      this.o.toRelay({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'handshake failed' });
      return;
    }

    this.o.toRelay({ t: 'accept', sessionId });
    mine.keyed = new KeyedAttempt({
      accepted,
      devices: () => this.o.devices(),
      send: (chunk) => this.o.sendChunk(channel, chunk),
      onRefused: () => {
        this.attempts.delete(channel);
        this.o.toRelay({ t: 'end', sessionId, error: 'device_key_not_accepted' });
      },
      onDevice: (device, sealed) => {
        this.attempts.delete(channel);
        this.o.toApp({ t: 'device_used', id: device.id, at: this.o.now() });
        this.open({ sessionId, channel, device, sealed });
      },
    });
  }

  /** Lets in a device that proved its key. */
  open({ sessionId, channel, device, sealed }: { sessionId: string; channel: number; device: CuDevice; sealed: DesktopChannel }): void {
    const s: Session = { id: crypto.randomUUID(), sessionId, channel, device, sealed, open: false, pendingBytes: 0, sending: Promise.resolve() };
    this.sessions.set(channel, s);
    this.o.toRelay({ t: 'admitted', sessionId });
    void this.send(s, { k: 'gate', state: 'open' }).then(() => {
      if (!this.isCurrent(s)) return;
      s.open = true;
      this.o.toApp({ t: 'cu_open', sessionId: s.id, deviceId: device.id, kind: device.kind, name: device.name });
    });
  }

  frame(channel: number, chunk: Uint8Array): void {
    this.attempts.get(channel)?.keyed?.frame(chunk);
    const s = this.sessions.get(channel);
    if (!s) return;
    // A device sends nothing until the gate is open.
    if (s.open) void this.receive(s, chunk);
    else void this.finish(s, 'desktop_stopped');
  }

  /** A message from the app. Here and in `end` the id is the one in `cu_open`. */
  out(id: string, m: object): void {
    const s = this.find((x) => x.id === id);
    if (s?.open) void this.send(s, { k: 'cu', m });
  }

  /** The app ends a session. What it sent before still arrives. */
  end(id: string, error: DesktopError): void {
    const s = this.find((x) => x.id === id);
    if (s) void this.finish(s, error);
  }

  /** The relay says that the other side left; the id is the relay's. */
  gone(sessionId: string): void {
    for (const [channel, a] of this.attempts) if (a.sessionId === sessionId) this.drop(channel, a);
    const s = this.find((x) => x.sessionId === sessionId);
    if (s) this.close(s);
  }

  /** Ends the sessions of every device whose id is not in `keep`. An attempt reads the list itself. */
  removeDevices(keep: ReadonlySet<string>): void {
    for (const s of [...this.sessions.values()]) if (!keep.has(s.device.id)) void this.finish(s, 'desktop_stopped');
  }

  /** Ends everything. Resolves when the relay was told. */
  async closeAll(): Promise<void> {
    for (const [channel, a] of this.attempts) {
      this.drop(channel, a);
      this.o.toRelay({ t: 'end', sessionId: a.sessionId, error: 'desktop_stopped' });
    }
    await Promise.all([...this.sessions.values()].map((s) => this.finish(s, 'desktop_stopped')));
  }

  private isCurrent(s: Session): boolean {
    return this.sessions.get(s.channel) === s;
  }

  private find(is: (s: Session) => boolean): Session | undefined {
    return [...this.sessions.values()].find(is);
  }

  private drop(channel: number, a: Attempt): void {
    a.keyed?.dispose();
    this.attempts.delete(channel);
  }

  /** Seals and sends in order. What can't be sent ends the session: a gap would go unnoticed. */
  private send(s: Session, plain: DesktopPlaintext): Promise<void> {
    s.sending = s.sending
      .then(async () => {
        for (const chunk of await s.sealed.seal(enc.encode(JSON.stringify(plain)))) this.o.sendChunk(s.channel, chunk);
      })
      .catch(() => void this.finish(s, 'desktop_stopped'));
    return s.sending;
  }

  private async receive(s: Session, chunk: Uint8Array): Promise<void> {
    const opened = await s.sealed.open(chunk);
    if (!this.isCurrent(s)) return;
    if (opened === 'pending') {
      s.pendingBytes += chunk.length;
      // Not held until it is complete: it is too long already.
      if (s.pendingBytes > CU_LINE_MAX_BYTES) void this.finish(s, 'desktop_stopped');
      return;
    }
    s.pendingBytes = 0;
    const msg = opened && this.toMessage(s.id, opened);
    if (msg) this.o.toApp(msg);
    else void this.finish(s, 'desktop_stopped');
  }

  /** The message for the app, or null for one that is no computer-use message or that the app could not read. */
  private toMessage(id: string, opened: Uint8Array): SidecarToApp | null {
    if (opened.length > CU_LINE_MAX_BYTES) return null;
    const plain = parseDesktopPlaintext(dec.decode(opened));
    if (plain?.k !== 'cu' || !isReadable(plain.m, CU_DEPTH_MAX)) return null;
    const msg: SidecarToApp = { t: 'cu_in', sessionId: id, m: plain.m };
    return Buffer.byteLength(serializeSidecarMessage(msg)) <= CU_LINE_MAX_BYTES ? msg : null;
  }

  /** The session is over from here on; the relay hears of it once everything sent before has left. */
  private async finish(s: Session, error: DesktopError): Promise<void> {
    if (!this.isCurrent(s)) return;
    this.close(s);
    await s.sending;
    this.o.toRelay({ t: 'end', sessionId: s.sessionId, error });
  }

  private close(s: Session): void {
    this.sessions.delete(s.channel);
    this.leaving.set(s.channel, s);
    void s.sending.then(() => this.leaving.delete(s.channel));
    if (s.open) this.o.toApp({ t: 'cu_close', sessionId: s.id });
  }
}
