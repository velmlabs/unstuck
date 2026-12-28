// UI bridge between the `plan6` event stream of the computer-use engine and Desktop app state.
import type { TauriIpcDeps } from './bridge';
import type { LiveInput } from './live-input';
import { isPlan6Event, type AppToPlan6, type Plan6App, type Plan6Permit, type Plan6ToApp } from './plan6';

/** Made by the app itself when the engine ends because its settings are wrong. */
export interface CuSettingsError {
  t: 'error';
  error: 'settings';
  detail: string;
}

/**
 * Made by the app itself. `list`: the engine can't read it, so nothing in it counts. `show`: it counts, but can't be shown. `keep`: a step was
 * allowed, but only once. `ended`: the engine does not run. `remove`: that one is still allowed.
 */
export type CuPermitsError = { t: 'permits_error'; detail: string } & ({ about: 'list' | 'show' | 'keep' | 'ended' } | { about: 'remove'; id: number });

/** Made by the app itself: a goal of another device did not start, since the person has not agreed yet to what is sent now. */
export interface CuConsentNeeded {
  t: 'consent_needed';
  /** What the person calls that device. */
  name: string | null;
}

/** Made by the app itself: how the last copy of the shared folder of a phone went, or goes. For the main window only. */
export interface FilesState {
  t: 'files';
  state: 'copying' | 'done' | 'failed';
  at: number;
  to_phone: number;
  from_phone: number;
  /** Files that were different on each side. */
  kept_both: number;
  /** Files that were deleted on one side may come back, since it was forgotten that they were there. */
  may_return: boolean;
  /** Which files were left out, and why. After 100 of them the last one is "and N more". */
  skipped: string[];
  /** Why it failed. Can hold a path, so it is only for the person. */
  detail: string;
}

/** `none` takes back the last one: it was about a folder that is not shared any more. */
export type CuFilesEvent = FilesState | (Omit<FilesState, 'state'> & { state: 'none' });

/** Something that is done without asking. Rust adds the name of its agent, null for the person's own goals. */
export type CuPermit = Plan6Permit & { name?: string | null };

/** Rust adds this to a status with a goal, to a question and to a result. A name is the one in the list of devices on this computer. */
export type CuOwner = { kind: 'desktop' } | { kind: 'device'; name: string };

export type CuEvent = (Exclude<Plan6ToApp, { t: 'permits' }> & { owner?: CuOwner }) | { t: 'permits'; permits: CuPermit[] } | CuSettingsError | CuPermitsError | CuConsentNeeded | CuFilesEvent;

/** The name of the device that started the goal, null for the person at this computer, undefined when nothing says it. */
export function startedBy(event: object): string | null | undefined {
  const { owner } = event as { owner?: { kind?: unknown; name?: unknown } | null };
  const { kind, name } = owner ?? {};
  if (kind === 'device' && typeof name === 'string') return name;
  return kind === 'desktop' ? null : undefined;
}

/** What Rust adds to an error of the device. */
interface Found {
  why?: string[];
  log?: string;
  hidden?: { folder: string; file?: string };
}

export interface CuState {
  status: Extract<Plan6ToApp, { t: 'status' }> | null;
  /** Open from its own message until its `closed`, whatever the status says. */
  question: Extract<Plan6ToApp, { t: 'approve_request' | 'needs_you' }> | null;
  /** The id of the takeover that the person asked for without a goal. It is their own, so it is no question. */
  takeover: string | null;
  /** That was asked for and has not begun yet. */
  takeoverAsked: boolean;
  activity: { at: number; text: string }[];
  /** `hidden` as in `error`, until the device can be used again. */
  result: (Extract<Plan6ToApp, { t: 'result' }> & Pick<Found, 'hidden'>) | null;
  apps: Plan6App[];
  /**
   * `why`: what Rust found out about an error of the device, such as `wayland`. `log`: the folder with the log, when it found
   * nothing. `hidden`: where the engine keeps what it hides, when that is the reason.
   */
  error: ({ error: string; detail: string } & Found) | null;
  /** A goal was sent and its `result` has not come yet. */
  goalSent: boolean;
  /** The name of the device that started the goal under way, or the last one. Null for the person at this computer. */
  startedBy: string | null;
  /** A pause is about to end, by Resume or because the person gives the device back. */
  resuming: 'resume' | 'give back' | null;
  /** The id of the takeover that ends with Done once what the person typed has arrived. */
  answering: string | null;
  /** One of the two waits for what the person typed, and has for a moment. With `answering` until the takeover has ended. */
  stillTyping: boolean;
  /** Nothing on the screen has changed for a while in that time. With `resuming` only. */
  nothingChanges: boolean;
  /** The pause of the goal came from taking over, not from Pause. */
  pausedByTakeover: boolean;
  /** A pause ended before the device had said that all was done that was typed, and the engine drops the rest then. Until the person has read it. */
  typingUnsure: boolean;
  /** What the engine could not do of what the person did during a takeover, such as letters that were lost. Until they have read it. */
  handsNotice: string | null;
  /** The apps were asked for and have not come yet. The engine does nothing else in that time. */
  appsAsked: boolean;
  /** What is allowed for good, or why that can't be shown. Null as long as the engine has not said that it knows such a thing. */
  permits: { list: CuPermit[] } | { missing: 'list' | 'show' | 'ended'; detail: string } | null;
  /** The one that could not be removed, and why. */
  notRemoved: { id: number; detail: string } | null;
  /** Why something was allowed only once and not for good. Until the person has read it. */
  notKept: string | null;
  /** Whose goal did not start until the person agrees to what is sent. `seen`: they were led there already. */
  consentNeeded: { name: string | null; seen: boolean } | null;
  /** The last copy of the shared folder. Null when there was none since the app started. */
  files: FilesState | null;
}

export const MAX_CU_ACTIVITY = 200;

export function createCuState(): CuState {
  return {
    status: null,
    question: null,
    takeover: null,
    takeoverAsked: false,
    activity: [],
    result: null,
    apps: [],
    error: null,
    goalSent: false,
    startedBy: null,
    resuming: null,
    answering: null,
    stillTyping: false,
    nothingChanges: false,
    pausedByTakeover: false,
    typingUnsure: false,
    handsNotice: null,
    appsAsked: false,
    permits: null,
    notRemoved: null,
    notKept: null,
    consentNeeded: null,
    files: null,
  };
}

const NOT_COPIED = 'Not all files were copied.';

/** Why a copy failed, in the words of Rust. One of them says already that it did. */
export function notCopied(why: string): string {
  // The last file can have been there already: Unstuck then only looks at them once more.
  if (why === 'Copying was stopped.') return `${why} Some files may not have been copied.`;
  return why.startsWith('The files could not be copied.') ? why : `${NOT_COPIED} ${why}`.trimEnd();
}

/** Errors that are about one goal or one request, so the end of a goal ends them too. */
const ENDS_WITH_RESULT: readonly string[] = ['busy', 'bad_message', 'too_late', 'failed'];

/** Nothing is left of what the goal before did. */
const NEW_GOAL: Pick<CuState, 'result' | 'activity' | 'startedBy'> = { result: null, activity: [], startedBy: null };

const withActivity = (state: CuState, at: number, text: string): CuState => ({
  ...state,
  activity: [...state.activity, { at, text }].slice(-MAX_CU_ACTIVITY),
});

/** The engine doesn't send it, so its messages don't name it. */
function hiddenOf(event: CuEvent): Pick<Found, 'hidden'> {
  const { hidden } = event as { hidden?: { folder?: unknown; file?: unknown } };
  if (typeof hidden?.folder !== 'string') return {};
  return { hidden: { folder: hidden.folder, ...(typeof hidden.file === 'string' ? { file: hidden.file } : {}) } };
}

function whyOf(event: CuEvent): Found {
  const { why, log } = event as { why?: unknown; log?: unknown };
  const lost = hiddenOf(event);
  if (lost.hidden) return lost;
  if (Array.isArray(why) && why.length > 0) return { why: why.map(String) };
  return typeof log === 'string' ? { log } : {};
}

const isTakenOver = ({ status, takeover }: CuState) => status?.state !== 'offline' && (takeover !== null || Boolean(status?.takeover));

export function reduceCuEvent(state: CuState, event: CuEvent): CuState {
  switch (event.t) {
    case 'status': {
      // Offline without a goal is how the app says that the engine is gone.
      const gone = event.state === 'offline' && event.goal === null;
      const over =
        // It gets its keys when it starts.
        (gone && state.error?.error === 'models') ||
        (event.state === 'ready' && state.error?.error === 'device') ||
        (event.state !== 'offline' && state.error?.error === 'settings');
      const owner = startedBy(event);
      // It was not sent from here, so nothing has made room for it yet.
      const began = event.goal !== null && event.goal !== state.status?.goal && !state.goalSent;
      return {
        ...state,
        ...(began ? NEW_GOAL : {}),
        ...(owner !== undefined ? { startedBy: owner } : {}),
        status: event,
        error: over ? null : state.error,
        ...(event.state === 'ready' && state.result?.hidden ? { result: { ...state.result, hidden: undefined } } : {}),
        // No result and no apps will come.
        goalSent: gone ? false : state.goalSent,
        appsAsked: gone ? false : state.appsAsked,
        takeoverAsked: gone ? false : state.takeoverAsked,
      };
    }
    case 'needs_you':
      if (event.kind === 'takeover' && !state.goalSent && !state.status?.goal) {
        return { ...state, takeover: event.id, takeoverAsked: false };
      }
      return { ...state, question: event };
    case 'approve_request':
      return { ...state, question: event };
    case 'closed':
      if (state.takeover === event.id) return { ...state, takeover: null };
      return state.question?.id === event.id ? { ...state, question: null } : state;
    case 'activity':
      return withActivity(state, event.at, event.text);
    case 'files': {
      if (event.state === 'none') return { ...state, files: null };
      const next = { ...state, files: { ...event, state: event.state } };
      // The goal goes on without them.
      return event.state === 'failed' ? withActivity(next, event.at, notCopied(event.detail)) : next;
    }
    case 'result':
      return {
        ...state,
        result: { ...event, ...hiddenOf(event) },
        error: state.error && ENDS_WITH_RESULT.includes(state.error.error) ? null : state.error,
        goalSent: false,
      };
    case 'apps':
      return { ...state, apps: event.apps, appsAsked: false };
    case 'permits':
      return {
        ...state,
        permits: { list: event.permits },
        notRemoved: event.permits.some((permit) => permit.id === state.notRemoved?.id) ? state.notRemoved : null,
      };
    case 'consent_needed':
      return state.consentNeeded ? state : { ...state, consentNeeded: { name: event.name, seen: false } };
    case 'permits_error':
      if (event.about === 'keep') return { ...state, notKept: event.detail };
      if (event.about === 'remove') return { ...state, notRemoved: { id: event.id, detail: event.detail } };
      return { ...state, permits: { missing: event.about, detail: event.detail } };
    case 'error':
      // It is about what the person does there, and ends nothing.
      if (event.error === 'failed' && isTakenOver(state)) return { ...state, handsNotice: event.detail };
      return {
        ...state,
        error: { error: event.error, detail: event.detail, ...whyOf(event) },
        goalSent: event.error === 'settings' ? false : state.goalSent,
        appsAsked: false,
        takeoverAsked: false,
      };
    default:
      // The live picture and its text boxes are not kept here.
      return state;
  }
}

/** The device id of this computer. Those of phones start with `phone-`. */
export const HERE = 'here';

/** What one device says, and what is said to it. */
export interface CuTransport {
  send(cmd: AppToPlan6): Promise<void>;
  listen(handler: (event: CuEvent) => void): Promise<() => void>;
  /** The engine's latest reports, for a window that started listening after they were sent. */
  snapshot?(): Promise<CuEvent[]>;
}

export interface CuDeviceEvent {
  device: string;
  event: CuEvent;
}

/** The same for all devices. */
export interface CuHubTransport {
  send(device: string, cmd: AppToPlan6): Promise<void>;
  listen(handler: (event: CuDeviceEvent) => void): Promise<() => void>;
  snapshot?(): Promise<CuDeviceEvent[]>;
}

function isFilesEvent(v: unknown): v is CuFilesEvent {
  const e = v as Partial<Record<keyof FilesState, unknown>> | null | undefined;
  return (
    e?.t === 'files' &&
    ['copying', 'done', 'failed', 'none'].includes(e.state as string) &&
    [e.at, e.to_phone, e.from_phone, e.kept_both].every((n) => typeof n === 'number') &&
    Array.isArray(e.skipped) &&
    e.skipped.every((name) => typeof name === 'string') &&
    typeof e.detail === 'string' &&
    typeof e.may_return === 'boolean'
  );
}

function isCuEvent(v: unknown): v is CuEvent {
  if (isPlan6Event(v) || isFilesEvent(v)) return true;
  const asked = v as Partial<CuConsentNeeded> | null | undefined;
  if (asked?.t === 'consent_needed') return asked.name === null || typeof asked.name === 'string';
  const e = v as { t?: unknown; detail?: unknown; error?: unknown; about?: unknown; id?: unknown } | null | undefined;
  if (typeof e?.detail !== 'string') return false;
  if (e.t !== 'permits_error') return e.t === 'error' && e.error === 'settings';
  return e.about === 'remove' ? typeof e.id === 'number' : ['list', 'show', 'keep', 'ended'].includes(e.about as string);
}

/** Rust sends `{ device, …event }`, with the kind of device that a status names in `platform`. */
function readCuEvent(raw: unknown): CuDeviceEvent | null {
  if (!raw || typeof raw !== 'object') return null;
  const { device, platform, ...rest } = raw as Record<string, unknown>;
  const event = platform === undefined ? rest : { ...rest, device: platform };
  return typeof device === 'string' && isCuEvent(event) ? { device, event } : null;
}

export function createCuTransport(deps: TauriIpcDeps): CuHubTransport {
  return {
    async send(device, cmd): Promise<void> {
      await deps.invoke('cu_send', { device, cmd });
    },
    async listen(handler): Promise<() => void> {
      return deps.listen('plan6', (raw) => {
        const event = readCuEvent(raw.payload);
        if (event) handler(event);
      });
    },
    async snapshot(): Promise<CuDeviceEvent[]> {
      const events = await deps.invoke<unknown[]>('cu_snapshot');
      return Array.isArray(events) ? events.map(readCuEvent).filter((event) => event !== null) : [];
    },
  };
}

/** `n` counts from 1 after each `watch`. `w` and `h` are the size of the device's screen, not of the JPEG. */
export interface CuPicture {
  n: number;
  w: number;
  h: number;
  /** In base64. */
  jpeg: string;
}

export interface CuBridge {
  getState(): CuState;
  subscribe(listener: (state: CuState) => void): () => void;
  /** Every event as it is taken in, for a window that needs more than the state keeps, such as how a question ended. */
  onEvent(listener: (event: CuEvent) => void): () => void;
  /** Starts listening and catches up on what was said before. */
  start(): Promise<void>;
  /** Stops listening. The engine and its goal go on. */
  dispose(): void;
  sendGoal(goal: string): Promise<void>;
  /** Ends the goal. */
  stop(): Promise<void>;
  /** Ends a copy of the shared folder that is under way without a goal, and nothing else. */
  stopCopy(): Promise<void>;
  pause(): Promise<void>;
  /** Once the input has arrived. Whatever needs the pause again calls it off. */
  resume(how?: 'resume' | 'give back'): Promise<void>;
  /** Ends the wait of `resume` or `answer` for what was typed. The rest of it is lost, but not after a question of the agent. */
  giveBackNow(): Promise<void>;
  /** Gives the person the device: at once without a goal, else by pausing it. Not again while that is under way. */
  takeOver(): Promise<void>;
  /** What the person does on the live picture, in order. Never fails: what was typed must not get into a message about it. */
  input(input: LiveInput): Promise<void>;
  /** Asks for the list of apps, unless it is on its way. */
  askApps(): Promise<void>;
  /** Starts and stops the live picture. It is said again when the engine does something else, as after a new start. */
  watch(on: boolean): Promise<void>;
  /** Gets a new picture soon, also of a screen that stands still. Does nothing while nobody watches. */
  renewPicture(): Promise<void>;
  /** The receipt for a picture that is on the screen. */
  drawn(n: number): Promise<void>;
  /** Each picture once. */
  onPicture(cb: (picture: CuPicture) => void): () => void;
  /** `most` is how often a day it may then be done without asking, for `always` only. */
  approve(id: string, ...decision: ['once' | 'deny'] | ['always', number]): Promise<void>;
  /** Asks for the list of what is allowed for good. */
  askPermits(): Promise<void>;
  removePermit(id: number): Promise<void>;
  dismissNotKept(): void;
  /** The person has read what was lost of their input, or may have been. */
  dismissHandsNotice(): void;
  /** The person was led to the text about what is sent. */
  consentSeen(): void;
  /** They agreed, or computer use is off. */
  consentSettled(): void;
  /** Done waits until what was typed in that takeover has arrived. */
  answer(id: string, reply: { text: string } | { outcome: 'done' | 'cant_solve' }): Promise<void>;
}

export interface CuBridgeOptions {
  /** False in the question windows: only the main window may start and stop the live picture, and end a pause. */
  controlsPicture?: boolean;
  /** Looks again for a device that is not connected, while somebody waits for its picture. */
  looksAgain?: boolean;
}

/** How often a day something that is allowed for good can be done at most. */
export const MOST_A_DAY = 200;
export const isMost = (n: number | undefined): n is number => Number.isInteger(n) && n! >= 1 && n! <= MOST_A_DAY;

const LOOK_AGAIN_MS = 3000;

/** Longer than this, what ends the person's turn does not wait until their input is sent. */
const INPUT_WAIT_MS = 3000;
/**
 * Longer than this without a sign of the device, the person hears that, and the device is asked again. Slow apps take 15
 * letters a second, and the engine can put in 50 before it says anything. Some apps allow no pictures.
 */
const INPUT_STILL_MS = 15_000;
/** Shorter than this, nobody has to know that it waits. */
const STILL_TYPING_MS = 1500;
/** Letting go of no button does nothing on the device, but the engine tells the focus after it, once it has done all input. */
const ASK_FOCUS = { t: 'mouse', action: 'up', x: 0, y: 0, button: 'left' } as const;
/** Longer than this, a pause that was to end does not keep the buttons away. */
const RESUME_TAKES_MS = 5000;

/** The bridge to one device. */
export function createCuBridge(transport: CuTransport, { controlsPicture = true, looksAgain = false }: CuBridgeOptions = {}): CuBridge {
  let state = createCuState();
  const listeners = new Set<(state: CuState) => void>();
  const eventListeners = new Set<(event: CuEvent) => void>();
  let unlisten: (() => void) | null = null;
  let started = false;
  let generation = 0;
  /** Somebody looks at the live picture. */
  let watching = false;
  /** Nobody looks any more, but what was typed is still arriving, and only pictures show that. */
  let watchingInput = false;
  /** The engine did not take the end of it. */
  let stopFailed = false;
  /** The number of the last picture. */
  let last = 0;
  /** What was on it. */
  let lastJpeg = '';
  /** The last input is on its way. */
  let inputSent: Promise<void> = Promise.resolve();
  /** The device can still work on what was typed. */
  let isTyping = false;
  /** A pause was ended without knowing that. An engine that knows what was lost says so before the takeover ends. */
  let isUnsure = false;
  /** The person gives the device back without a goal, whatever was typed. */
  let isDropping = false;
  /** Somebody waits until the device has done all input. */
  let waitingForInput: { heard(event: CuEvent): void; end(isDone: boolean): void } | null = null;
  /** A resume that waits for the input. */
  let pendingResume: { done: Promise<void>; callOff: () => void } | null = null;
  let resumeTakesLong: ReturnType<typeof setTimeout> | undefined;
  let lookingAgain: ReturnType<typeof setInterval> | undefined;

  function setState(next: CuState): void {
    if (next === state) return;
    state = next;
    for (const listener of listeners) listener(state);
  }

  function setResuming(resuming: CuState['resuming']): void {
    clearTimeout(resumeTakesLong);
    if (state.resuming !== resuming) setState({ ...state, resuming });
  }

  const apply = (event: CuEvent): void => {
    // The engine repeats a picture that stays the same.
    if (event.t === 'focus' || (event.t === 'picture' && event.jpeg !== lastJpeg)) waitingForInput?.heard(event);
    if (event.t === 'picture') lastJpeg = event.jpeg;
    if (event.t === 'status') {
      // All pictures from before have arrived now.
      if (!event.watching) last = 0;
      // It fails when the engine has just ended. The first status of the next one brings it here again.
      if (event.watching !== (watching || watchingInput)) sayWatchAgain();
    } else if (event.t === 'picture') {
      if (stopFailed) sayWatchAgain();
      // Everything arrives in order, so a lower number is not a late picture but a new count.
      if (event.n === last) return;
      last = event.n;
    }
    const wasPaused = state.status?.paused;
    setState(reduceCuEvent(state, event));
    if (isUnsure && event.t === 'status' && !event.takeover) {
      isUnsure = false;
      if (state.handsNotice === null) setState({ ...state, typingUnsure: true });
    }
    if (event.t === 'status' && !event.paused) {
      if (wasPaused) pendingResume?.callOff();
      if (!pendingResume) setResuming(null);
      if (wasPaused && state.pausedByTakeover) setState({ ...state, pausedByTakeover: false });
    }
    if (event.t === 'result' || state.status?.state === 'offline' || !hasGoal()) endPause();
    if (state.answering !== null && (state.status?.state === 'offline' || askedForHands() !== state.answering)) stopAnswering();
    if (event.t === 'status') lookAgainWhileOffline();
    if (event.t === 'status' || event.t === 'result') endOldPause();
    for (const listener of eventListeners) listener(event);
  };

  /** A goal can end while it is paused. The engine keeps the pause, also for its next start, and would begin the next goal with it. */
  function endOldPause(): void {
    if (controlsPicture && state.status?.paused && !hasGoal()) void transport.send({ t: 'resume' }).catch(() => undefined);
  }

  const hasGoal = () => state.goalSent || Boolean(state.status?.goal);

  /** Nothing of a pause is left for what comes next. */
  function endPause(): void {
    pendingResume?.callOff();
    setResuming(null);
    if (state.pausedByTakeover) setState({ ...state, pausedByTakeover: false });
  }

  /** The open takeover that is a question, by its id. */
  const askedForHands = () =>
    state.takeover ?? (state.question?.t === 'needs_you' && state.question.kind === 'takeover' ? state.question.id : null);

  function stopAnswering(): void {
    if (state.answering === null) return;
    setState({ ...state, answering: null, stillTyping: false });
    isDropping = false;
    waitingForInput?.end(false);
  }

  /** What the person typed just before still arrives. */
  async function waitFor(input: Promise<unknown>): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    await Promise.race([input, new Promise<void>((resolve) => void (timer = setTimeout(resolve, INPUT_WAIT_MS)))]);
    clearTimeout(timer);
  }

  /**
   * Until the device has done all input, however long that takes. False when it did not say so. Pictures come at any
   * time, so they only show that it is still at it. The engine looks for the focus only when no input waits, and one look
   * can have been under way when the input came: so the second answer is the one that counts. The engine leaves out what
   * is too much at once, also the question for the focus, and answers it only while it has to send pictures. With
   * `isPatient` it does not end because nothing changes: what comes next would drop the rest of the input.
   */
  function inputDone(isPatient: boolean): Promise<boolean> {
    return new Promise((resolve) => {
      let answers = 0;
      let isAsked = false;
      let quiet: ReturnType<typeof setTimeout> | undefined;
      const moment = setTimeout(() => setState({ ...state, stillTyping: true }), STILL_TYPING_MS);
      const goOn = () => {
        clearTimeout(quiet);
        quiet = setTimeout(isStill, INPUT_STILL_MS);
      };
      const askFocus = () => void transport.send(ASK_FOCUS).catch(() => undefined);
      const isStill = () => {
        if (!isPatient) return mine.end(false);
        if (!state.nothingChanges) setState({ ...state, nothingChanges: true });
        if (isAsked) askFocus();
        goOn();
      };
      const mine = {
        heard(event: CuEvent) {
          goOn();
          if (state.nothingChanges) setState({ ...state, nothingChanges: false });
          if (event.t !== 'focus' || !isAsked) return;
          answers += 1;
          if (answers === 1) askFocus();
          else mine.end(true);
        },
        end(isDone: boolean) {
          clearTimeout(quiet);
          clearTimeout(moment);
          waitingForInput = null;
          if (state.stillTyping && state.answering === null) setState({ ...state, stillTyping: false, nothingChanges: false });
          if (watchingInput) {
            watchingInput = false;
            sayWatchAgain();
          }
          resolve(isDone);
        },
      };
      waitingForInput = mine;
      goOn();
      if (!watching) {
        watchingInput = true;
        sayWatchAgain();
      }
      void inputSent.then(() => {
        if (waitingForInput !== mine) return;
        isAsked = true;
        askFocus();
      });
    });
  }

  function resume(how: NonNullable<CuState['resuming']> = 'resume'): Promise<void> {
    if (pendingResume) return pendingResume.done;
    // At the end of a pause the engine drops the input that it has not come to. After an answer it does not.
    const isHeld = state.status?.takeover && state.status.state === 'agent';
    let stopWaiting = () => undefined as void;
    const calledOff = new Promise<void>((resolve) => void (stopWaiting = resolve));
    const input = isHeld && isTyping ? inputDone(true) : waitFor(Promise.race([inputSent, calledOff])).then(() => true);
    const mine = {
      done: input.then(async (isDone) => {
        if (pendingResume !== mine) return;
        pendingResume = null;
        const { pausedByTakeover } = state;
        setState({ ...state, pausedByTakeover: false });
        // The end of the takeover can be heard before this is through.
        isUnsure = !isDone;
        try {
          await transport.send({ t: 'resume' });
        } catch (e) {
          isUnsure = false;
          setResuming(null);
          setState({ ...state, pausedByTakeover });
          throw e;
        }
        // In a question of the agent the device goes on with it.
        if (askedForHands() === null) isTyping = false;
        if (!state.status?.paused) setResuming(null);
        else if (state.resuming) resumeTakesLong = setTimeout(() => setResuming(null), RESUME_TAKES_MS);
      }),
      callOff() {
        pendingResume = null;
        stopWaiting();
        waitingForInput?.end(false);
        setResuming(null);
      },
    };
    pendingResume = mine;
    setResuming(how);
    return mine.done;
  }

  async function doneOnceTyped(id: string): Promise<void> {
    if (state.answering !== null) return;
    setState({ ...state, answering: id });
    // The engine takes Done only after all input, so it can be said before that.
    await inputDone(false);
    if (state.answering !== id || isDropping) return;
    try {
      // The engine takes it after all input from before, and says itself what was lost.
      await transport.send({ t: 'needs_you_answer', id, outcome: 'done' });
      isTyping = false;
    } catch (e) {
      stopAnswering();
      throw e;
    }
  }

  async function giveBackNow(): Promise<void> {
    // Only a stop drops what waits in the engine, also after Done, and that would end a goal too.
    if (state.answering === null || hasGoal()) return waitingForInput?.end(false);
    if (isDropping) return;
    isDropping = isUnsure = true;
    waitingForInput?.end(false);
    try {
      await transport.send({ t: 'stop_agent' });
      isTyping = false;
    } catch (e) {
      isUnsure = false;
      stopAnswering();
      throw e;
    }
  }

  async function pause(byTakeover: boolean): Promise<void> {
    pendingResume?.callOff();
    setResuming(null);
    isUnsure = false;
    setState({ ...state, pausedByTakeover: byTakeover });
    try {
      await transport.send({ t: 'pause' });
    } catch (e) {
      setState({ ...state, pausedByTakeover: false });
      throw e;
    }
  }

  function dismissHandsNotice(): void {
    if (state.typingUnsure || state.handsNotice !== null) setState({ ...state, typingUnsure: false, handsNotice: null });
  }

  async function takeOver(): Promise<void> {
    dismissHandsNotice();
    if (!hasGoal()) return ask('takeoverAsked', 'takeover');
    pendingResume?.callOff();
    // A resume that was sent already ends this pause.
    if (!state.status?.paused || state.resuming) await pause(true);
  }

  async function sayWatch(): Promise<void> {
    const on = watching || watchingInput;
    stopFailed = false;
    if (on) last = 0;
    try {
      await transport.send({ t: 'watch', on });
    } catch (e) {
      stopFailed = !on && !watching;
      throw e;
    }
  }

  function sayWatchAgain(): void {
    if (controlsPicture) void sayWatch().catch(() => undefined);
  }

  /** The engine looks for a lost device only when it gets a goal or is asked for the picture. */
  function lookAgainWhileOffline(): void {
    if (looksAgain && started && watching && state.status?.state === 'offline') {
      lookingAgain ??= setInterval(sayWatchAgain, LOOK_AGAIN_MS);
    } else {
      clearInterval(lookingAgain);
      lookingAgain = undefined;
    }
  }

  async function ask(flag: 'appsAsked' | 'takeoverAsked', t: 'apps' | 'takeover'): Promise<void> {
    if (state[flag]) return;
    setState({ ...state, [flag]: true });
    try {
      await transport.send({ t });
    } catch (e) {
      setState({ ...state, [flag]: false });
      throw e;
    }
  }

  const onEvent: CuBridge['onEvent'] = (listener) => {
    eventListeners.add(listener);
    return () => {
      eventListeners.delete(listener);
    };
  };

  return {
    getState: () => state,

    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    onEvent,

    async start(): Promise<void> {
      if (started) return;
      started = true;
      const gen = ++generation;
      // The snapshot is older than anything heard from now on, so live events wait for it. Otherwise it could
      // bring back a question that has been closed since.
      let waiting: CuEvent[] | null = [];
      const off = await transport.listen((event) => {
        if (waiting) waiting.push(event);
        else apply(event);
      });
      if (gen !== generation) {
        off();
        return;
      }
      unlisten = off;
      const missed = (await transport.snapshot?.().catch(() => [])) ?? [];
      if (gen !== generation) return;
      const events = [...missed, ...waiting];
      waiting = null;
      events.forEach(apply);
    },

    dispose(): void {
      started = false;
      generation += 1;
      unlisten?.();
      unlisten = null;
      pendingResume?.callOff();
      stopAnswering();
      setResuming(null);
      lookAgainWhileOffline();
    },

    dismissHandsNotice,

    async sendGoal(goal: string): Promise<void> {
      dismissHandsNotice();
      endPause();
      const wasSent = state.goalSent;
      const { startedBy: before } = state;
      setState({
        ...state,
        ...NEW_GOAL,
        // Wrong settings stay wrong whatever is sent.
        error: state.error?.error === 'settings' ? state.error : null,
        goalSent: true,
      });
      try {
        await transport.send({ t: 'goal', goal });
      } catch (e) {
        setState({ ...state, goalSent: wasSent, startedBy: state.startedBy ?? before });
        throw e;
      }
    },

    async stop(): Promise<void> {
      pendingResume?.callOff();
      stopAnswering();
      await transport.send({ t: 'stop_agent' });
    },
    stopCopy: () => transport.send({ t: 'stop_copy' }),
    pause: () => pause(false),
    resume,
    giveBackNow,

    askApps: () => ask('appsAsked', 'apps'),
    takeOver,

    input(input) {
      if (input.t === 'text' || (input.t === 'key' && input.action === 'down')) isTyping = true;
      inputSent = inputSent.then(() => transport.send(input)).catch(() => undefined);
      return inputSent;
    },

    async watch(on: boolean): Promise<void> {
      watching = on;
      watchingInput = !on && waitingForInput !== null;
      lookAgainWhileOffline();
      if (watchingInput) return;
      await sayWatch();
    },

    async renewPicture(): Promise<void> {
      // Only the end is said here. The engine answers with a status, after all pictures from before, and `apply` then
      // starts it again: the engine begins with a picture, whether anything changed or not.
      if (watching) await transport.send({ t: 'watch', on: false });
    },

    drawn: (n) => transport.send({ t: 'drawn', n }),

    onPicture: (cb) =>
      onEvent((event) => {
        if (event.t === 'picture') cb(event);
      }),

    async approve(id, decision, most?: number): Promise<void> {
      if (decision === 'always') {
        if (!isMost(most)) throw new Error(`It must be a number from 1 to ${MOST_A_DAY}.`);
        return transport.send({ t: 'approve', id, decision, most });
      }
      if (decision !== 'once' && decision !== 'deny') throw new Error("decision must be 'once', 'always' or 'deny'");
      await transport.send({ t: 'approve', id, decision });
    },
    askPermits: () => transport.send({ t: 'permits' }),
    async removePermit(id): Promise<void> {
      setState({ ...state, notRemoved: null });
      await transport.send({ t: 'permit_remove', id });
    },
    dismissNotKept: () => setState({ ...state, notKept: null }),
    consentSeen: () => state.consentNeeded && setState({ ...state, consentNeeded: { ...state.consentNeeded, seen: true } }),
    consentSettled: () => state.consentNeeded && setState({ ...state, consentNeeded: null }),

    async answer(id, reply): Promise<void> {
      if ('outcome' in reply && reply.outcome === 'done' && isTyping && askedForHands() === id) return doneOnceTyped(id);
      await waitFor(inputSent);
      await transport.send(
        'text' in reply ? { t: 'needs_you_answer', id, text: reply.text } : { t: 'needs_you_answer', id, outcome: reply.outcome },
      );
    },
  };
}

export interface CuOpenQuestion {
  device: string;
  question: NonNullable<CuState['question']>;
}

/** The devices, each with a bridge of its own. */
export interface CuHub {
  /** Always the same one for a device. It is there before its engine has said anything. */
  device(id: string): CuBridge;
  /** The open questions of all devices, first come first. The same list until it changes. */
  questions(): readonly CuOpenQuestion[];
  /** Hears when `questions` has changed. */
  subscribe(listener: () => void): () => void;
  onEvent(listener: (event: CuDeviceEvent) => void): () => void;
  start(): Promise<void>;
  dispose(): void;
}

export function createCuHub(transport: CuHubTransport, options?: CuBridgeOptions): CuHub {
  const bridges = new Map<string, CuBridge>();
  const handlers = new Map<string, (event: CuEvent) => void>();
  const listeners = new Set<() => void>();
  const eventListeners = new Set<(event: CuDeviceEvent) => void>();
  let questions: readonly CuOpenQuestion[] = [];
  let unlisten: (() => void) | null = null;
  let heard = () => {};
  const listening = new Promise<void>((resolve) => (heard = resolve));

  const snapshot = async (): Promise<CuDeviceEvent[]> => (await transport.snapshot?.().catch(() => [])) ?? [];

  function takeQuestion(device: string, question: CuState['question']): void {
    if (questions.find((q) => q.device === device)?.question === (question ?? undefined)) return;
    questions = questions.filter((q) => q.device !== device);
    if (question) questions = [...questions, { device, question }];
    for (const listener of listeners) listener();
  }

  function device(id: string): CuBridge {
    const known = bridges.get(id);
    if (known) return known;
    const bridge = createCuBridge(
      {
        send: (cmd) => transport.send(id, cmd),
        async listen(handler) {
          handlers.set(id, handler);
          return () => void handlers.delete(id);
        },
        async snapshot() {
          await listening;
          return (await snapshot()).filter((e) => e.device === id).map((e) => e.event);
        },
      },
      // This computer can only be waiting for the person, and each look would ask them for permission again.
      { ...options, looksAgain: id !== HERE },
    );
    bridges.set(id, bridge);
    bridge.subscribe((state) => takeQuestion(id, state.question));
    bridge.onEvent((event) => {
      for (const listener of eventListeners) listener({ device: id, event });
    });
    void bridge.start();
    return bridge;
  }

  return {
    device,
    questions: () => questions,

    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },

    onEvent(listener) {
      eventListeners.add(listener);
      return () => void eventListeners.delete(listener);
    },

    async start(): Promise<void> {
      unlisten = await transport.listen((e) => {
        device(e.device);
        handlers.get(e.device)?.(e.event);
      });
      heard();
      for (const e of await snapshot()) device(e.device);
    },

    dispose(): void {
      unlisten?.();
      unlisten = null;
      for (const bridge of bridges.values()) bridge.dispose();
    },
  };
}
