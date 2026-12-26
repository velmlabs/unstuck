// Sidecar stdio JSON-lines protocol between the Desktop app and `unstuck-engine desktop-host`.
import { DESKTOP_ERRORS, DEVICE_KEY_ID_RE, type CheckKind, type DesktopError, type DeviceKind } from '@velmlabs/unstuck-protocol';

export type ApproveDecision = 'once' | 'always' | 'deny';
export type NeedsYouOutcome = 'done' | 'cant_solve';
export type SidecarStatusState = 'ready' | 'agent' | 'needs_you' | 'offline';
export type SidecarErrorCode = DesktopError | 'auth_revoked' | 'profile_error';

export interface SidecarTabInfo {
  id: string;
  title: string;
  url: string;
}

export interface SidecarAgentInfo {
  keyName: string;
  profileId: string;
  profileName: string;
  /** Connected with a device key; the name and `deviceId` then come from the device list. */
  keyed: boolean;
  deviceId?: string;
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

/** A device that may control this computer. Holds a secret: never log one or a message with one. */
export interface HostDevice {
  id: string;
  name: string;
  kind: DeviceKind;
  /** 32 bytes, base64url. */
  key: string;
}

/**
 * An "Always allow" grant: this key may connect to this profile without a prompt (when askEveryConnect is off).
 * For an agent with a device key, `keyId` is `device:<device id>`.
 */
export interface AllowedKey {
  keyId: string;
  profileId: string;
}

export type AppToSidecar =
  | {
      t: 'start';
      relayUrl: string;
      desktopToken: string;
      privateKeyJwk: JsonWebKey;
      profilesDir: string;
      downloadsDir: string;
      allowPrivate: boolean;
      askEveryConnect: boolean;
      allowedKeys: AllowedKey[];
      /** Missing: none. */
      devices?: HostDevice[];
      /** Refuse agents without a device key. Missing: false. */
      onlyKeyed?: boolean;
    }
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
  | { t: 'settings'; allowPrivate: boolean; askEveryConnect: boolean; allowedKeys: AllowedKey[] }
  /**
   * The whole list, each time it or the switch changes. The app always sends both; when either is unusable the parser
   * gives an empty list and no `onlyKeyed`, which means that the switch stays as it is.
   */
  | { t: 'devices'; devices: HostDevice[]; onlyKeyed?: boolean }
  /** A computer-use message for a session that `cu_open` named. Ignored when that session is over. */
  | { t: 'cu_out'; sessionId: string; m: object }
  | { t: 'cu_end'; sessionId: string; error: DesktopError }
  | { t: 'quit' };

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
      keyed: boolean;
      deviceId?: string;
    }
  /** An agent proved that it holds this device's key. */
  | { t: 'device_used'; id: string; at: number }
  /**
   * A device is connected for computer use. Name and kind come from the device list. `sessionId` is the engine's own in
   * every `cu_*` message, not the relay's.
   */
  | { t: 'cu_open'; sessionId: string; deviceId: string; kind: DeviceKind; name: string }
  /** A message from it, unread: the app decides what the device may send. */
  | { t: 'cu_in'; sessionId: string; m: object }
  /** Comes once for every `cu_open`, also after `cu_end`. */
  | { t: 'cu_close'; sessionId: string }
  /** The request is over: answered (in any window), timed out, or the agent left. */
  | { t: 'approval_closed'; sessionId: string }
  | { t: 'needs_you'; site: string; kind: CheckKind }
  | { t: 'activity'; at: number; text: string }
  | { t: 'error'; error: SidecarErrorCode; detail?: string }
  | { t: 'always_allowed'; keyId: string; keyHint: string; keyName: string; profileId: string; profileName: string };

const CHECK_KINDS: readonly string[] = ['challenge', 'approval', 'login', '2fa'];
const STATUS_STATES: readonly string[] = ['ready', 'agent', 'needs_you', 'offline'];
const SIDECAR_ERRORS: readonly string[] = [...DESKTOP_ERRORS, 'auth_revoked', 'profile_error'];

function isObj(v: unknown): v is Record<string, unknown> {
  return !!v && typeof v === 'object' && !Array.isArray(v);
}

function isNonEmptyString(v: unknown): v is string {
  return typeof v === 'string' && v.length > 0;
}

function isAllowedKeys(v: unknown): v is AllowedKey[] {
  return Array.isArray(v) && v.every((x) => isObj(x) && isNonEmptyString(x.keyId) && isNonEmptyString(x.profileId));
}

function isDeviceKind(v: unknown): v is DeviceKind {
  return v === 'phone' || v === 'agent';
}

function isDesktopError(v: unknown): v is DesktopError {
  return (DESKTOP_ERRORS as readonly unknown[]).includes(v);
}

function isDevice(v: unknown): v is HostDevice {
  return (
    isObj(v) &&
    typeof v.id === 'string' &&
    DEVICE_KEY_ID_RE.test(v.id) &&
    typeof v.name === 'string' &&
    isDeviceKind(v.kind) &&
    typeof v.key === 'string'
  );
}

/** The usable entries: a damaged one counts as removed, so it can't keep the rest of the list from applying. */
function readDevices(v: unknown, warn: (text: string) => void): HostDevice[] {
  if (!Array.isArray(v)) {
    warn('unusable device list: no device is accepted');
    return [];
  }
  const devices = v.filter(isDevice).map(({ id, name, kind, key }) => ({ id, name, kind, key }));
  if (devices.length < v.length) warn(`damaged device entries ignored: ${v.length - devices.length}`);
  return devices;
}

function readOnlyKeyed(v: unknown, warn: (text: string) => void): boolean {
  if (typeof v === 'boolean') return v;
  warn('unusable setting onlyKeyed: only agents with a device key are accepted');
  return true;
}

/** `keyed` and, when there is one, `deviceId`. */
function hasKeyedFields(v: Record<string, unknown>): boolean {
  return typeof v.keyed === 'boolean' && (v.deviceId === undefined || typeof v.deviceId === 'string');
}

function isTabInfo(v: unknown): v is SidecarTabInfo {
  return isObj(v) && typeof v.id === 'string' && typeof v.title === 'string' && typeof v.url === 'string';
}

function isAgentInfo(v: unknown): v is SidecarAgentInfo {
  if (!isObj(v)) return false;
  if (typeof v.keyName !== 'string' || typeof v.profileId !== 'string' || typeof v.profileName !== 'string') return false;
  if (!hasKeyedFields(v)) return false;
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
  return isObj(v) && typeof v.domain === 'string' && typeof v.cookieCount === 'number' && Number.isFinite(v.cookieCount) && v.cookieCount >= 0;
}

/** Null for a message that is ignored. `warn` hears about unusable devices, which let nobody in; it never quotes them. */
export function parseAppToSidecar(raw: string, warn: (text: string) => void = () => {}): AppToSidecar | null {
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isObj(v) || typeof v.t !== 'string') return null;

  switch (v.t) {
    case 'start':
      if (
        !isNonEmptyString(v.relayUrl) ||
        !isNonEmptyString(v.desktopToken) ||
        !isObj(v.privateKeyJwk) ||
        !isNonEmptyString(v.profilesDir) ||
        !isNonEmptyString(v.downloadsDir) ||
        typeof v.allowPrivate !== 'boolean' ||
        typeof v.askEveryConnect !== 'boolean' ||
        !isAllowedKeys(v.allowedKeys)
      ) {
        return null;
      }
      return {
        ...v,
        ...(v.devices !== undefined ? { devices: readDevices(v.devices, warn) } : {}),
        ...(v.onlyKeyed !== undefined ? { onlyKeyed: readOnlyKeyed(v.onlyKeyed, warn) } : {}),
      } as AppToSidecar;

    case 'approve':
      if (!isNonEmptyString(v.sessionId)) return null;
      if (v.decision !== 'once' && v.decision !== 'always' && v.decision !== 'deny') return null;
      return v as AppToSidecar;

    case 'stop_agent':
    case 'profile_list':
    case 'quit':
      return { t: v.t };

    case 'open_agent_browser':
      if (v.profileId !== undefined && typeof v.profileId !== 'string') return null;
      return v.profileId !== undefined ? { t: 'open_agent_browser', profileId: v.profileId } : { t: 'open_agent_browser' };

    case 'profile_create':
      if (typeof v.name !== 'string') return null;
      return { t: 'profile_create', name: v.name };

    case 'profile_rename':
      if (!isNonEmptyString(v.id) || typeof v.name !== 'string') return null;
      return { t: 'profile_rename', id: v.id, name: v.name };

    case 'profile_wipe':
    case 'profile_delete':
    case 'profile_sites':
      if (!isNonEmptyString(v.id)) return null;
      return { t: v.t, id: v.id };

    case 'profile_clear_site':
      if (!isNonEmptyString(v.id) || !isNonEmptyString(v.domain)) return null;
      return { t: 'profile_clear_site', id: v.id, domain: v.domain };

    case 'needs_you_answer':
      if (v.outcome !== 'done' && v.outcome !== 'cant_solve') return null;
      return { t: 'needs_you_answer', outcome: v.outcome };

    case 'settings':
      if (typeof v.allowPrivate !== 'boolean' || typeof v.askEveryConnect !== 'boolean' || !isAllowedKeys(v.allowedKeys)) {
        return null;
      }
      return {
        t: 'settings',
        allowPrivate: v.allowPrivate,
        askEveryConnect: v.askEveryConnect,
        allowedKeys: v.allowedKeys.map(({ keyId, profileId }) => ({ keyId, profileId })),
      };

    case 'devices':
      if (typeof v.onlyKeyed !== 'boolean' || !Array.isArray(v.devices)) return { t: 'devices', devices: readDevices(null, warn) };
      return { t: 'devices', devices: readDevices(v.devices, warn), onlyKeyed: v.onlyKeyed };

    case 'cu_out':
      if (!isNonEmptyString(v.sessionId) || !isObj(v.m)) return null;
      return { t: 'cu_out', sessionId: v.sessionId, m: v.m };

    case 'cu_end':
      if (!isNonEmptyString(v.sessionId) || !isDesktopError(v.error)) return null;
      return { t: 'cu_end', sessionId: v.sessionId, error: v.error };

    default:
      return null;
  }
}

export function parseSidecarToApp(raw: string): SidecarToApp | null {
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isObj(v) || typeof v.t !== 'string') return null;

  switch (v.t) {
    case 'status':
      if (typeof v.state !== 'string' || !STATUS_STATES.includes(v.state)) return null;
      if (v.agent !== undefined && !isAgentInfo(v.agent)) return null;
      return v as SidecarToApp;

    case 'profiles':
      if (!Array.isArray(v.profiles) || !v.profiles.every(isProfileInfo)) return null;
      return v as SidecarToApp;

    case 'profile_sites':
      if (!isNonEmptyString(v.id) || !Array.isArray(v.sites) || !v.sites.every(isProfileSiteInfo)) return null;
      return v as SidecarToApp;

    case 'approve_request':
      if (
        !isNonEmptyString(v.sessionId) ||
        !isNonEmptyString(v.keyId) ||
        typeof v.keyName !== 'string' ||
        typeof v.keyHint !== 'string' ||
        !isNonEmptyString(v.profileId) ||
        typeof v.profileName !== 'string' ||
        !hasKeyedFields(v)
      ) {
        return null;
      }
      return v as SidecarToApp;

    case 'device_used':
      if (!isNonEmptyString(v.id) || typeof v.at !== 'number') return null;
      return v as SidecarToApp;

    case 'cu_open':
      if (!isNonEmptyString(v.sessionId) || !isNonEmptyString(v.deviceId) || !isDeviceKind(v.kind) || typeof v.name !== 'string') return null;
      return v as SidecarToApp;

    case 'cu_in':
      return isNonEmptyString(v.sessionId) && isObj(v.m) ? (v as SidecarToApp) : null;

    case 'cu_close':
    case 'approval_closed':
      return isNonEmptyString(v.sessionId) ? (v as SidecarToApp) : null;

    case 'needs_you':
      if (typeof v.site !== 'string' || typeof v.kind !== 'string' || !CHECK_KINDS.includes(v.kind)) return null;
      return v as SidecarToApp;

    case 'activity':
      if (typeof v.at !== 'number' || typeof v.text !== 'string') return null;
      return v as SidecarToApp;

    case 'error':
      if (typeof v.error !== 'string' || !SIDECAR_ERRORS.includes(v.error)) return null;
      if (v.detail !== undefined && typeof v.detail !== 'string') return null;
      return v as SidecarToApp;

    case 'always_allowed':
      if (
        !isNonEmptyString(v.keyId) ||
        typeof v.keyHint !== 'string' ||
        typeof v.keyName !== 'string' ||
        !isNonEmptyString(v.profileId) ||
        typeof v.profileName !== 'string'
      ) {
        return null;
      }
      return v as SidecarToApp;

    default:
      return null;
  }
}

export function serializeSidecarMessage(msg: SidecarToApp): string {
  return JSON.stringify(msg);
}
