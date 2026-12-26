// Runtime-agnostic: gives a desktop goals over a keyed connection (connect.ts) and follows them. The desktop decides
// what is allowed; the messages are in protocol/src/computer-use.ts.
import {
  THIS_COMPUTER,
  parseControllerMessage,
  parseDesktopMessage,
  type ControllerMessage,
  type CuError,
  type DesktopMessage,
} from '@velmlabs/unstuck-protocol';
import { newSessionId } from '../session/tokens';
import {
  DesktopBridgeError,
  openDesktopConnection,
  type DesktopBridgeErrorCode,
  type DesktopConnectOptions,
  type DesktopConnection,
  type DesktopRef,
} from './connect';

/** How long the desktop may take to tell its status, or to answer anything but a goal. */
const ANSWER_MS = 10_000;

export const GOAL_MAY_STILL_RUN =
  'The goal may still be running. Connect again with the same device key: status shows it, and stop ends it.';

const REFUSALS: Record<CuError, string> = {
  busy: 'The desktop is working on a goal. Try again when it has finished.',
  off: 'Computer use is switched off on the desktop. A person can switch it on in Unstuck Desktop.',
  not_yours: 'That goal was not started with this device key, so it cannot be changed from here.',
  unknown_device: 'The desktop does not have the device that this was for.',
  no_credits: 'There are no Unstuck Cloud credits left, so the goal did not start. Add credits and try again.',
  cloud_unreachable: 'The desktop could not reach Unstuck Cloud, so the goal did not start. Try again in a moment.',
  too_late: 'That goal has already ended.',
  bad_message: 'The desktop could not read the message. Update Unstuck on both computers and try again.',
};
/** The desktop can be newer and give a reason that is not in the list. */
const refusalText = (code: string): string =>
  Object.hasOwn(REFUSALS, code)
    ? REFUSALS[code as CuError]
    : 'The desktop refused this for a reason that this version does not know. Update Unstuck and try again.';
/** `not_yours` for a resume of one's own goal. */
const PAUSED_BY_PERSON = 'A person paused this at the desktop. Only they can let it go on.';
const NO_ANSWER = 'The desktop did not answer in time.';
const DESKTOP_BUSY = 'Another connection to this desktop is open. Try again when it has closed, or use Stop on the desktop.';

export type ComputerStatus = Extract<DesktopMessage, { t: 'status' }>;
export type ComputerResult = Extract<DesktopMessage, { t: 'result' }>;
export type ComputerApp = { name: string; allowed: boolean; commands: boolean };

export interface GoalResult {
  /** The goal was reached. */
  ok: boolean;
  /** The desktop checked that it was reached. */
  confirmed: boolean;
  /** It was stopped, here or on the desktop. */
  cancelled: boolean;
  text: string;
  seconds: number;
}

/** A goal that the desktop did not start. */
export interface ComputerRefusal {
  /** The goal's id. */
  goal?: string;
  /** One of `CuError`, or a word of a newer desktop. */
  code: string;
  message: string;
}

export interface GoalOptions {
  onActivity?(line: { at: number; text: string }): void;
  /** Stops the goal; it then resolves with `cancelled`. */
  signal?: AbortSignal;
}

/** The text that comes from the desktop is not cleaned for a terminal. */
export interface RemoteComputer {
  readonly desktop: DesktopRef;
  /** The key's four words, to compare with the desktop's device list. */
  readonly words: string;
  status(): ComputerStatus;
  onStatus(cb: (status: ComputerStatus) => void): () => void;
  /** The last result of a goal that this object did not start, such as one that ended while nobody was connected. */
  lastResult(): ComputerResult | null;
  /** The same for a goal that the desktop refused. */
  lastRefusal(): ComputerRefusal | null;
  /**
   * Resolves when the goal ends, also without success; rejects when the desktop refuses it or the connection is lost (the
   * goal may then go on). While the status says `waiting`, a person has to answer on the desktop.
   */
  goal(text: string, o?: GoalOptions): Promise<GoalResult>;
  /** These three act on the goal started with this device key, also from an earlier connection. */
  stop(): Promise<void>;
  pause(): Promise<void>;
  resume(): Promise<void>;
  apps(): Promise<ComputerApp[]>;
  close(): void;
}

export class ComputerError extends Error {
  constructor(
    /** Or a word of a newer desktop. */
    readonly code: CuError | DesktopBridgeErrorCode | (string & {}),
    message: string,
  ) {
    super(message);
    this.name = 'ComputerError';
  }
}

function asComputerError(e: unknown): unknown {
  if (!(e instanceof DesktopBridgeError)) return e;
  return new ComputerError(e.code, e.code === 'desktop_busy' ? DESKTOP_BUSY : e.message);
}

/** What is wrong with a goal's text, or null. */
export function checkGoal(text: string): string | null {
  const fits = parseControllerMessage({ device: THIS_COMPUTER, t: 'goal', id: 'only-checked', goal: text });
  return fits && text.trim() ? null : 'A goal is 1 to 4000 characters of text.';
}

/** A caller's callback that throws must not end the connection. */
function callUser<T>(name: string, cb: ((value: T) => void) | undefined, value: T): void {
  try {
    cb?.(value);
  } catch (e) {
    console.error(`Unstuck: your ${name} handler threw (${String((e as Error)?.message ?? e)}); the connection goes on`);
  }
}

/** Something waiting for the desktop. `hear` gets every message until it settles. */
interface Waiting {
  hear(m: DesktopMessage): void;
  lost(e: ComputerError): void;
}

/** Opens a computer-use connection; without a device key it fails before any request. */
export async function openComputer(o: Omit<DesktopConnectOptions, 'purpose' | 'profile'>): Promise<RemoteComputer> {
  let conn: DesktopConnection;
  try {
    conn = await openDesktopConnection({ ...o, purpose: 'computer-use' });
  } catch (e) {
    throw asComputerError(e);
  }

  const waiting = new Set<Waiting>();
  const statusCallbacks = new Set<(status: ComputerStatus) => void>();
  /** The goals that goal() follows, oldest first. */
  const following = new Set<string>();
  let status: ComputerStatus | undefined;
  let lastResult: ComputerResult | null = null;
  let lastRefusal: ComputerRefusal | null = null;
  /** The pauses and resumes that the desktop has not confirmed, oldest first; one that timed out may still take effect. */
  let unconfirmed: { id: string; paused: boolean }[] = [];
  let endedGoal: string | undefined;
  let lost: ComputerError | null = null;

  const end = (e: ComputerError) => {
    if (lost) return;
    lost = e;
    for (const w of [...waiting]) w.lost(e);
  };

  /** Settles with the first value that `read` returns, with what it throws, or when the connection or the time ends. */
  const until = <T>(read: (m: DesktopMessage) => T | undefined, timeoutMs?: number, noAnswer = NO_ANSWER) =>
    new Promise<T>((resolve, reject) => {
      if (lost) return reject(lost);
      const settle = (act: () => void) => {
        waiting.delete(w);
        clearTimeout(timer);
        act();
      };
      const w: Waiting = {
        hear(m) {
          try {
            const value = read(m);
            if (value !== undefined) settle(() => resolve(value));
          } catch (e) {
            settle(() => reject(e));
          }
        },
        lost: (e) => settle(() => reject(e)),
      };
      const timer =
        timeoutMs === undefined
          ? undefined
          : setTimeout(() => w.lost(new ComputerError('desktop_offline', noAnswer)), timeoutMs);
      waiting.add(w);
    });

  const send = (m: ControllerMessage) => {
    conn.send({ k: 'cu', m }).catch((e: unknown) => end(asComputerError(e) as ComputerError));
  };

  /** Throws when `m` refuses what was asked. */
  const checkRefusal = (m: DesktopMessage, what: ControllerMessage['t'], id?: string) => {
    if (m.t === 'refused' && m.what === what && (m.id === undefined || m.id === id)) {
      // The desktop also says it of a goal that is not one's own.
      const isMine = status?.goal?.mine === true && status.goal.id === id;
      const byPerson = what === 'resume' && m.error === 'not_yours' && isMine;
      throw new ComputerError(m.error, byPerson ? PAUSED_BY_PERSON : refusalText(m.error));
    }
  };

  conn.onMessage((plain) => {
    const m = plain.k === 'cu' ? parseDesktopMessage(plain.m) : null;
    if (m?.device !== THIS_COMPUTER) return;
    if (m.t === 'status') {
      status = m;
      unconfirmed = unconfirmed.filter((u) => u.id === m.goal?.id || following.has(u.id)); // the goals that are not over
      while (unconfirmed[0]?.id === m.goal?.id && unconfirmed[0]?.paused === m.paused) unconfirmed.shift();
    }
    if (m.t === 'result') {
      endedGoal = m.goal;
      if (!following.has(m.goal)) lastResult = m;
    }
    if (m.t === 'refused' && m.what === 'goal' && (m.id === undefined ? following.size === 0 : !following.has(m.id))) {
      lastRefusal = { ...(m.id !== undefined ? { goal: m.id } : {}), code: m.error, message: refusalText(m.error) };
    }
    for (const w of [...waiting]) w.hear(m);
    if (m.t === 'status') for (const cb of [...statusCallbacks]) callUser('onStatus', cb, m);
  });
  conn.onClose((e) => end(asComputerError(e) as ComputerError));

  try {
    await until((m) => (m.t === 'status' ? m : undefined), ANSWER_MS);
  } catch (e) {
    conn.close();
    throw e;
  }

  /** One's own goal: the one in the status unless it just ended, else the oldest that the status does not show yet. */
  const ownGoal = (): string => {
    const shown = status!.goal;
    const id = shown?.mine && shown.id !== endedGoal ? shown.id : [...following][0];
    if (id === undefined) throw new ComputerError('not_yours', 'You have no goal running on this desktop.');
    return id;
  };

  /** Tells whether a goal that the status showed is gone; a status from before the goal began says nothing about it. */
  const watchForEnd = (id: string) => {
    let shown = status!.goal?.id === id;
    return (m: DesktopMessage): boolean => {
      if (m.t === 'result') return m.goal === id;
      if (m.t !== 'status') return false;
      const before = shown;
      shown = m.goal?.id === id;
      return before && !shown;
    };
  };

  const setPaused = async (paused: boolean) => {
    const t = paused ? 'pause' : 'resume';
    const id = ownGoal();
    const isSo = () => status!.goal?.id === id && status!.paused === paused;
    if (unconfirmed.length === 0 && isSo()) return;
    const asked = { id, paused };
    unconfirmed.push(asked);
    const hasEnded = watchForEnd(id);
    const done = until((m) => {
      checkRefusal(m, t, id);
      if (hasEnded(m)) throw new ComputerError('too_late', REFUSALS.too_late);
      return (m.t === 'status' && m.goal?.id === id && m.paused === paused) || undefined;
    }, ANSWER_MS);
    send({ device: THIS_COMPUTER, t, id });
    try {
      await done;
      // The desktop did it after everything that was sent before, and says nothing more about that.
      const at = unconfirmed.indexOf(asked);
      if (!paused) unconfirmed = unconfirmed.filter((u, i) => i > at || u.id !== id);
    } catch (e) {
      const silent = (e as ComputerError).code === 'desktop_offline';
      // The desktop tells its status only when it changes, so silence is also the answer to what was so already.
      const already = silent && !lost && isSo();
      // One that got no answer may still take effect.
      if (!silent || already) unconfirmed = unconfirmed.filter((u) => u !== asked);
      if (!already) throw e;
    }
  };

  return {
    desktop: conn.desktop,
    words: conn.words!, // there is always a key here
    status: () => status!,
    lastResult: () => lastResult,
    lastRefusal: () => lastRefusal,

    onStatus(cb) {
      statusCallbacks.add(cb);
      return () => void statusCallbacks.delete(cb);
    },

    async goal(text, { onActivity, signal } = {}) {
      const problem = checkGoal(text);
      if (problem) throw new ComputerError('bad_message', problem);
      if (lost) throw new ComputerError(lost.code, 'The connection to the desktop is closed, so the goal did not start.');
      if (signal?.aborted) return { ok: false, confirmed: false, cancelled: true, text: '', seconds: 0 };

      const id = newSessionId();
      const stop = () => send({ device: THIS_COMPUTER, t: 'stop', id });
      following.add(id);
      signal?.addEventListener('abort', stop, { once: true });
      const result = until<GoalResult>((m) => {
        checkRefusal(m, 'goal', id);
        if (signal?.aborted && m.t === 'refused' && m.what === 'stop' && m.id === id) {
          const ended = 'The goal had already ended when it was to be stopped, but its result did not arrive.';
          throw new ComputerError(m.error, m.error === 'too_late' ? ended : `The desktop did not stop the goal. ${GOAL_MAY_STILL_RUN}`);
        }
        if (m.t === 'activity' && m.goal === id) callUser('onActivity', onActivity, { at: m.at, text: m.text });
        if (m.t !== 'result' || m.goal !== id) return undefined;
        const { ok, confirmed, cancelled, text, seconds } = m;
        return { ok, confirmed, cancelled, text, seconds };
      });
      send({ device: THIS_COMPUTER, t: 'goal', id, goal: text });
      try {
        return await result;
      } catch (e) {
        if (e !== lost) throw e;
        throw new ComputerError(lost!.code, `The connection to the desktop was lost (${lost!.message}). ${GOAL_MAY_STILL_RUN}`);
      } finally {
        following.delete(id);
        signal?.removeEventListener('abort', stop);
      }
    },

    async stop() {
      const id = ownGoal();
      const hasEnded = watchForEnd(id);
      const done = until((m) => {
        checkRefusal(m, 'stop', id);
        return hasEnded(m) || undefined;
      }, ANSWER_MS, `${NO_ANSWER} The stop was sent and may still take effect: check the status.`);
      send({ device: THIS_COMPUTER, t: 'stop', id });
      await done;
    },
    pause: () => setPaused(true),
    resume: () => setPaused(false),

    apps() {
      const apps = until((m) => {
        checkRefusal(m, 'apps');
        return m.t === 'apps' ? m.apps : undefined;
      }, ANSWER_MS);
      if (!lost) send({ device: THIS_COMPUTER, t: 'apps' });
      return apps;
    },

    close() {
      end(new ComputerError('desktop_offline', 'connection closed'));
      conn.close();
    },
  };
}
