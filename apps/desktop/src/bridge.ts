// UI bridge between the Tauri sidecar event stream and Desktop app state.
import { DESKTOP_ERRORS, type CheckKind, type DesktopError } from '@velmlabs/unstuck-protocol';

export type ApproveDecision = 'once' | 'always' | 'deny';
export type NeedsYouOutcome = 'done' | 'cant_solve';
export type SidecarStatusState = 'ready' | 'agent' | 'needs_you' | 'offline';
/** `engine_failed` comes from the app itself: the engine could not start, or stopped. */
export type SidecarErrorCode = DesktopError | 'auth_revoked' | 'profile_error' | 'engine_failed';

export interface SidecarTabInfo {
  id: string;
  title: string;
  url: string;
}

export interface SidecarAgentInfo {
  keyName: string;
  profileId: string;
  profileName: string;
  /** Connected with a device key; the name then comes from the device list. */
  keyed?: boolean;
  site?: string;
  tabs?: SidecarTabInfo[];
}

export interface SidecarProfileInfo {
  id: string;
  name: string;
  isDefault: boolean;
  active: boolean;
}

export interface SidecarProfileSiteInfo {
  domain: string;
  cookieCount: number;
}

/** An "always allow" grant: this key on this profile only. */
export interface AllowedKeyPair {
  keyId: string;
  profileId: string;
}

/** Messages the webview may send. `start` and `quit` are sent only by Rust, which also
 * checks the message type against the sending window. */
export type AppToSidecar =
  | { t: 'approve'; sessionId: string; decision: ApproveDecision }
  | { t: 'stop_agent' }
  | { t: 'open_agent_browser'; profileId?: string }
  | { t: 'profile_list' }
  | { t: 'profile_create'; name: string }
  | { t: 'profile_rename'; id: string; name: string }
  | { t: 'profile_wipe'; id: string }
  | { t: 'profile_delete'; id: string }
  | { t: 'profile_sites'; id: string }
  | { t: 'profile_clear_site'; id: string; domain: string }
  | { t: 'needs_you_answer'; outcome: NeedsYouOutcome }
  | { t: 'settings'; allowPrivate: boolean; askEveryConnect: boolean; allowedKeys: AllowedKeyPair[] };

export type SidecarToApp =
  | { t: 'status'; state: SidecarStatusState; agent?: SidecarAgentInfo }
  | { t: 'profiles'; profiles: SidecarProfileInfo[] }
  | { t: 'profile_sites'; id: string; sites: SidecarProfileSiteInfo[] }
  | {
      t: 'approve_request';
      sessionId: string;
      keyId: string;
      keyName: string;
      keyHint: string;
      profileId: string;
      profileName: string;
      keyed?: boolean;
    }
  /** The request is over: answered (in any window), timed out, or the agent left. */
  | { t: 'approval_closed'; sessionId: string }
  | { t: 'needs_you'; site: string; kind: CheckKind }
  | { t: 'activity'; at: number; text: string }
  | { t: 'error'; error: SidecarErrorCode; detail?: string }
  | { t: 'always_allowed'; keyId: string; keyHint: string; keyName: string; profileId: string; profileName: string };

export interface ActivityEntry {
  at: number;
  text: string;
}

export interface PendingApproval {
  sessionId: string;
  keyId: string;
  keyName: string;
  keyHint: string;
  profileId: string;
  profileName: string;
  /** The agent proved that it holds a device key. Without it, `keyName` is only what the agent calls itself. */
  keyed?: boolean;
}

/** A granted pair plus the names shown in Settings. */
export interface AlwaysAllowedEntry extends AllowedKeyPair {
  keyHint: string;
  keyName: string;
  profileName: string;
}

export interface NeedsYouPrompt {
  site: string;
  kind: CheckKind;
}

export interface SidecarErrorState {
  error: SidecarErrorCode;
  detail?: string;
}

export interface DesktopAppState {
  status: SidecarStatusState;
  agent: SidecarAgentInfo | null;
  profiles: SidecarProfileInfo[];
  profileSitesById: Record<string, SidecarProfileSiteInfo[]>;
  pendingApproval: PendingApproval | null;
  needsYou: NeedsYouPrompt | null;
  activity: ActivityEntry[];
  lastError: SidecarErrorState | null;
  alwaysAllowed: AlwaysAllowedEntry[];
}

export const MAX_ACTIVITY_ENTRIES = 200;

const CHECK_KINDS: readonly string[] = ['challenge', 'approval', 'login', '2fa'];
const STATUS_STATES: readonly string[] = ['ready', 'agent', 'needs_you', 'offline'];
const SIDECAR_ERRORS: readonly string[] = [...DESKTOP_ERRORS, 'auth_revoked', 'profile_error', 'engine_failed'];

function isObj(v: unknown): v is Record<string, unknown> {
  return !!v && typeof v === 'object' && !Array.isArray(v);
}

function isNonEmptyString(v: unknown): v is string {
  return typeof v === 'string' && v.length > 0;
}

function isKeyed(v: unknown): boolean {
  return v === undefined || typeof v === 'boolean';
}

function isTabInfo(v: unknown): v is SidecarTabInfo {
  return isObj(v) && typeof v.id === 'string' && typeof v.title === 'string' && typeof v.url === 'string';
}

function isAgentInfo(v: unknown): v is SidecarAgentInfo {
  if (!isObj(v)) return false;
  if (typeof v.keyName !== 'string' || typeof v.profileId !== 'string' || typeof v.profileName !== 'string') return false;
  if (!isKeyed(v.keyed)) return false;
  if (v.site !== undefined && typeof v.site !== 'string') return false;
  if (v.tabs !== undefined && (!Array.isArray(v.tabs) || !v.tabs.every(isTabInfo))) return false;
  return true;
}

function isProfileInfo(v: unknown): v is SidecarProfileInfo {
  return (
    isObj(v) &&
    typeof v.id === 'string' &&
    typeof v.name === 'string' &&
    typeof v.isDefault === 'boolean' &&
    typeof v.active === 'boolean'
  );
}

function isProfileSiteInfo(v: unknown): v is SidecarProfileSiteInfo {
  return (
    isObj(v) &&
    typeof v.domain === 'string' &&
    typeof v.cookieCount === 'number' &&
    Number.isFinite(v.cookieCount) &&
    v.cookieCount >= 0
  );
}

export function isSidecarEvent(v: unknown): v is SidecarToApp {
  if (!isObj(v) || typeof v.t !== 'string') return false;

  switch (v.t) {
    case 'status':
      return (
        typeof v.state === 'string' &&
        STATUS_STATES.includes(v.state) &&
        (v.agent === undefined || isAgentInfo(v.agent))
      );
    case 'profiles':
      return Array.isArray(v.profiles) && v.profiles.every(isProfileInfo);
    case 'profile_sites':
      return typeof v.id === 'string' && v.id.length > 0 && Array.isArray(v.sites) && v.sites.every(isProfileSiteInfo);
    case 'approve_request':
      return (
        typeof v.sessionId === 'string' &&
        v.sessionId.length > 0 &&
        isNonEmptyString(v.keyId) &&
        typeof v.keyName === 'string' &&
        typeof v.keyHint === 'string' &&
        isNonEmptyString(v.profileId) &&
        typeof v.profileName === 'string' &&
        isKeyed(v.keyed)
      );
    case 'approval_closed':
      return isNonEmptyString(v.sessionId);
    case 'needs_you':
      return typeof v.site === 'string' && typeof v.kind === 'string' && CHECK_KINDS.includes(v.kind);
    case 'activity':
      return typeof v.at === 'number' && typeof v.text === 'string';
    case 'error':
      return (
        typeof v.error === 'string' &&
        SIDECAR_ERRORS.includes(v.error) &&
        (v.detail === undefined || typeof v.detail === 'string')
      );
    case 'always_allowed':
      return (
        isNonEmptyString(v.keyId) &&
        isNonEmptyString(v.profileId) &&
        typeof v.keyHint === 'string' &&
        typeof v.keyName === 'string' &&
        typeof v.profileName === 'string'
      );
    default:
      return false;
  }
}

export function createInitialState(): DesktopAppState {
  return {
    status: 'offline',
    agent: null,
    profiles: [],
    profileSitesById: {},
    pendingApproval: null,
    needsYou: null,
    activity: [],
    lastError: null,
    alwaysAllowed: [],
  };
}

/** A report from the engine means it is running again. */
function withoutEngineFailure(error: SidecarErrorState | null): SidecarErrorState | null {
  return error?.error === 'engine_failed' ? null : error;
}

export function reduceSidecarEvent(state: DesktopAppState, event: SidecarToApp): DesktopAppState {
  switch (event.t) {
    case 'status':
      return {
        ...state,
        status: event.state,
        agent: event.agent ?? null,
        needsYou: event.state === 'needs_you' ? state.needsYou : null,
        pendingApproval: event.state === 'offline' ? null : state.pendingApproval,
        lastError: event.state === 'ready' || event.state === 'agent' ? null : withoutEngineFailure(state.lastError),
      };

    case 'profiles':
      return {
        ...state,
        profiles: [...event.profiles],
        lastError: withoutEngineFailure(state.lastError),
      };

    case 'profile_sites':
      return {
        ...state,
        profileSitesById: {
          ...state.profileSitesById,
          [event.id]: [...event.sites],
        },
      };

    case 'approve_request':
      return {
        ...state,
        pendingApproval: {
          sessionId: event.sessionId,
          keyId: event.keyId,
          keyName: event.keyName,
          keyHint: event.keyHint,
          profileId: event.profileId,
          profileName: event.profileName,
          keyed: event.keyed,
        },
      };

    case 'approval_closed':
      return state.pendingApproval?.sessionId === event.sessionId ? { ...state, pendingApproval: null } : state;

    case 'needs_you':
      return {
        ...state,
        status: 'needs_you',
        needsYou: {
          site: event.site,
          kind: event.kind,
        },
      };

    case 'activity': {
      const next = [...state.activity, { at: event.at, text: event.text }];
      const trimmed = next.length > MAX_ACTIVITY_ENTRIES ? next.slice(next.length - MAX_ACTIVITY_ENTRIES) : next;
      return {
        ...state,
        activity: trimmed,
      };
    }

    case 'error':
      return {
        ...state,
        // The request ended with the engine: Review would have nothing to show.
        pendingApproval: event.error === 'engine_failed' ? null : state.pendingApproval,
        lastError: event.detail !== undefined ? { error: event.error, detail: event.detail } : { error: event.error },
      };

    case 'always_allowed':
      return state.alwaysAllowed.some((a) => a.keyId === event.keyId && a.profileId === event.profileId)
        ? state
        : {
            ...state,
            alwaysAllowed: [
              ...state.alwaysAllowed,
              {
                keyId: event.keyId,
                keyHint: event.keyHint,
                keyName: event.keyName,
                profileId: event.profileId,
                profileName: event.profileName,
              },
            ],
          };
  }
}

export interface SidecarTransport {
  send(cmd: AppToSidecar): Promise<void>;
  listen(handler: (event: SidecarToApp) => void): Promise<() => void>;
  /** The engine's latest reports (profiles, status), for a window that started listening after they were sent. */
  snapshot?(): Promise<SidecarToApp[]>;
}

export interface TauriIpcDeps {
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  listen: <T = unknown>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;
}

export function createTauriTransport(deps: TauriIpcDeps): SidecarTransport {
  return {
    async send(cmd: AppToSidecar): Promise<void> {
      await deps.invoke('sidecar_send', { cmd });
    },
    async listen(handler: (event: SidecarToApp) => void): Promise<() => void> {
      return deps.listen('sidecar', (raw) => {
        if (isSidecarEvent(raw.payload)) {
          handler(raw.payload);
        }
      });
    },
    async snapshot(): Promise<SidecarToApp[]> {
      const events = await deps.invoke<unknown[]>('sidecar_snapshot');
      return Array.isArray(events) ? events.filter(isSidecarEvent) : [];
    },
  };
}

export type StateListener = (state: DesktopAppState) => void;

export interface SidecarBridge {
  getState(): DesktopAppState;
  subscribe(listener: StateListener): () => void;
  start(): Promise<void>;
  stop(): void;
  send(cmd: AppToSidecar): Promise<void>;
  approve(sessionId: string, decision: ApproveDecision): Promise<void>;
  stopAgent(): Promise<void>;
  openAgentBrowser(profileId?: string): Promise<void>;
  listProfileSites(id: string): Promise<void>;
  clearProfileSite(id: string, domain: string): Promise<void>;
  answerNeedsYou(outcome: NeedsYouOutcome): Promise<void>;
  dismissError(): void;
}

export function createSidecarBridge(transport: SidecarTransport): SidecarBridge {
  let state = createInitialState();
  const listeners = new Set<StateListener>();
  let unlisten: (() => void) | null = null;
  let started = false;
  let generation = 0;

  function setState(next: DesktopAppState): void {
    if (next === state) return;
    state = next;
    for (const listener of listeners) {
      listener(state);
    }
  }

  return {
    getState: () => state,

    subscribe(listener: StateListener): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    async start(): Promise<void> {
      if (started) return;
      started = true;
      const gen = ++generation;
      const off = await transport.listen((event) => {
        setState(reduceSidecarEvent(state, event));
      });
      if (!started || gen !== generation) {
        off();
        return;
      }
      unlisten = off;
      // The engine may have reported before this window listened (it starts with the app): catch up.
      const missed = await transport.snapshot?.().catch(() => []);
      if (gen !== generation) return;
      for (const event of missed ?? []) setState(reduceSidecarEvent(state, event));
    },

    stop(): void {
      started = false;
      generation += 1;
      if (!unlisten) return;
      unlisten();
      unlisten = null;
    },

    async send(cmd: AppToSidecar): Promise<void> {
      await transport.send(cmd);
    },

    async approve(sessionId: string, decision: ApproveDecision): Promise<void> {
      if (state.pendingApproval?.sessionId === sessionId) {
        setState({ ...state, pendingApproval: null });
      }
      await transport.send({ t: 'approve', sessionId, decision });
    },

    async stopAgent(): Promise<void> {
      await transport.send({ t: 'stop_agent' });
    },

    async openAgentBrowser(profileId?: string): Promise<void> {
      const cmd: AppToSidecar = profileId !== undefined ? { t: 'open_agent_browser', profileId } : { t: 'open_agent_browser' };
      await transport.send(cmd);
    },

    async listProfileSites(id: string): Promise<void> {
      await transport.send({ t: 'profile_sites', id });
    },

    async clearProfileSite(id: string, domain: string): Promise<void> {
      await transport.send({ t: 'profile_clear_site', id, domain });
    },

    async answerNeedsYou(outcome: NeedsYouOutcome): Promise<void> {
      setState({ ...state, needsYou: null });
      await transport.send({ t: 'needs_you_answer', outcome });
    },

    dismissError(): void {
      if (state.lastError) {
        setState({ ...state, lastError: null });
      }
    },
  };
}
