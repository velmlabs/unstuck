// Local desktop settings, persisted local activity, and hub navigation state.
import type { ActivityEntry, AllowedKeyPair, AlwaysAllowedEntry, SidecarStatusState } from './bridge';
import type { AuthMode } from './auth';

export type HubTab =
  | 'overview'
  | 'browsers'
  | 'computer-use'
  | 'history'
  | 'activity'
  | 'keys'
  | 'billing'
  | 'settings'
  | 'inbox'
  | 'devices';

export interface LocalSettings {
  computerName: string;
  startAtLogin: boolean;
  askEveryConnect: boolean;
  allowPrivate: boolean;
  /** "Always allow" grants: one key on one profile each. */
  allowedKeys: AlwaysAllowedEntry[];
  firstRunDone: boolean;
}

export const DEFAULT_LOCAL_SETTINGS: LocalSettings = {
  computerName: 'My Computer',
  startAtLogin: false,
  askEveryConnect: true,
  allowPrivate: false,
  allowedKeys: [],
  firstRunDone: false,
};

export const MAX_PERSISTED_LOCAL_ACTIVITY = 50;

const SETTINGS_STORAGE_KEY = 'unstuck.desktop.settings.v1';
const ACTIVITY_STORAGE_KEY = 'unstuck.desktop.activity.v1';

function isAllowedEntry(v: unknown): v is AlwaysAllowedEntry {
  if (!v || typeof v !== 'object') return false;
  const e = v as Record<string, unknown>;
  return (
    typeof e.keyId === 'string' &&
    e.keyId.length > 0 &&
    typeof e.profileId === 'string' &&
    e.profileId.length > 0 &&
    typeof e.keyHint === 'string' &&
    typeof e.keyName === 'string' &&
    typeof e.profileName === 'string'
  );
}

/** Older versions stored key hints (strings) only; those are dropped so the user re-approves. */
export function migrateAllowedKeys(raw: unknown): AlwaysAllowedEntry[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter(isAllowedEntry)
    .map(({ keyId, keyHint, keyName, profileId, profileName }) => ({ keyId, keyHint, keyName, profileId, profileName }));
}

export function allowedKeyPairs(entries: AlwaysAllowedEntry[]): AllowedKeyPair[] {
  return entries.map(({ keyId, profileId }) => ({ keyId, profileId }));
}

/** The device a grant is for, if it is for one with a device key. */
export function deviceIdOf({ keyId }: AllowedKeyPair): string | null {
  return keyId.startsWith('device:') ? keyId.slice('device:'.length) : null;
}

export interface DesktopSettingsStore {
  load(): LocalSettings;
  save(settings: LocalSettings): void;
  loadActivity(): ActivityEntry[];
  saveActivity(entries: ActivityEntry[]): void;
}

export function createBrowserSettingsStore(storage?: Storage): DesktopSettingsStore {
  const store = storage ?? (typeof localStorage !== 'undefined' ? localStorage : undefined);

  return {
    load(): LocalSettings {
      try {
        const raw = store?.getItem(SETTINGS_STORAGE_KEY);
        if (!raw) return { ...DEFAULT_LOCAL_SETTINGS };
        const parsed = JSON.parse(raw) as Partial<LocalSettings>;
        return {
          computerName: typeof parsed.computerName === 'string' && parsed.computerName.trim() ? parsed.computerName : DEFAULT_LOCAL_SETTINGS.computerName,
          startAtLogin: Boolean(parsed.startAtLogin),
          askEveryConnect: parsed.askEveryConnect !== false,
          allowPrivate: Boolean(parsed.allowPrivate),
          allowedKeys: migrateAllowedKeys(parsed.allowedKeys),
          firstRunDone: Boolean(parsed.firstRunDone),
        };
      } catch {
        return { ...DEFAULT_LOCAL_SETTINGS };
      }
    },

    save(settings: LocalSettings): void {
      try {
        store?.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
      } catch {
        // Ignore storage quota / disabled storage errors
      }
    },

    loadActivity(): ActivityEntry[] {
      try {
        const raw = store?.getItem(ACTIVITY_STORAGE_KEY);
        if (!raw) return [];
        const parsed = JSON.parse(raw) as unknown;
        if (!Array.isArray(parsed)) return [];
        return parsed
          .filter((e): e is ActivityEntry => Boolean(e && typeof e === 'object' && typeof e.at === 'number' && typeof e.text === 'string'))
          .slice(-MAX_PERSISTED_LOCAL_ACTIVITY);
      } catch {
        return [];
      }
    },

    saveActivity(entries: ActivityEntry[]): void {
      try {
        store?.setItem(ACTIVITY_STORAGE_KEY, JSON.stringify(entries.slice(-MAX_PERSISTED_LOCAL_ACTIVITY)));
      } catch {
        // Ignore storage errors
      }
    },
  };
}

export interface TabDescriptor {
  id: HubTab;
  label: string;
}

const CLOUD_TABS: TabDescriptor[] = [
  { id: 'overview', label: 'Overview' },
  { id: 'browsers', label: 'Browsers & Sessions' },
  { id: 'computer-use', label: 'Computer use' },
  { id: 'inbox', label: 'Inbox' },
  { id: 'devices', label: 'Devices' },
  { id: 'history', label: 'History' },
  { id: 'keys', label: 'API Keys' },
  { id: 'billing', label: 'Billing' },
  { id: 'settings', label: 'Settings' },
];

const SELF_HOSTED_TABS: TabDescriptor[] = [
  { id: 'overview', label: 'Overview' },
  { id: 'browsers', label: 'Browsers & Sessions' },
  { id: 'computer-use', label: 'Computer use' },
  { id: 'devices', label: 'Devices' },
  { id: 'activity', label: 'Activity' },
  { id: 'settings', label: 'Settings' },
];

export function visibleTabsForMode(mode: AuthMode, _opts?: { includePhase2?: boolean }): TabDescriptor[] {
  if (mode === 'self-hosted') return SELF_HOSTED_TABS;
  return CLOUD_TABS;
}

export function statusLabel(status: SidecarStatusState): string {
  switch (status) {
    case 'ready':
      return 'Ready';
    case 'agent':
      return 'Agent connected';
    case 'needs_you':
      return 'Needs you';
    case 'offline':
      return 'Offline';
  }
}

export function buildConnectSnippet(computerName: string): { js: string; cli: string } {
  // Quoted, never stripped: Cloud finds the desktop by its exact name.
  const name = computerName.trim() || DEFAULT_LOCAL_SETTINGS.computerName;
  const shell = name.replace(/[\\"$`]/g, '\\$&');
  return {
    js: `const rb = await unstuck.remoteBrowser({ desktop: ${JSON.stringify(name)} });\nconst browser = await chromium.connectOverCDP(rb.wsEndpoint);`,
    cli: `npx -y @velmlabs/unstuck-engine desktop connect --desktop "${shell}"`,
  };
}

export function errorMessage(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}
