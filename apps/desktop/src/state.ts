// Local desktop settings, persisted local activity, and hub navigation state.
import type { ActivityEntry, SidecarStatusState } from './bridge';
import type { AuthMode } from './auth';

export type HubTab =
  | 'overview'
  | 'browsers'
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
  allowedKeys: string[];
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
          allowedKeys: Array.isArray(parsed.allowedKeys) ? parsed.allowedKeys.filter((k): k is string => typeof k === 'string') : [],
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
  { id: 'inbox', label: 'Inbox' },
  { id: 'history', label: 'History' },
  { id: 'keys', label: 'API Keys' },
  { id: 'billing', label: 'Billing' },
  { id: 'settings', label: 'Settings' },
];

const PHASE2_CLOUD_SLOTS: TabDescriptor[] = [
  { id: 'devices', label: 'Devices' },
];

const SELF_HOSTED_TABS: TabDescriptor[] = [
  { id: 'overview', label: 'Overview' },
  { id: 'browsers', label: 'Browsers & Sessions' },
  { id: 'activity', label: 'Activity' },
  { id: 'settings', label: 'Settings' },
];

export function visibleTabsForMode(mode: AuthMode, opts?: { includePhase2?: boolean }): TabDescriptor[] {
  if (mode === 'self-hosted') return SELF_HOSTED_TABS;
  if (opts?.includePhase2) {
    return [CLOUD_TABS[0]!, CLOUD_TABS[1]!, CLOUD_TABS[2]!, ...PHASE2_CLOUD_SLOTS, ...CLOUD_TABS.slice(3)];
  }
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
  const safeName = computerName.replace(/['"\\]/g, '') || 'My Computer';
  return {
    js: `const rb = await unstuck.remoteBrowser({ desktop: '${safeName}' });\nconst browser = await chromium.connectOverCDP(rb.wsEndpoint);`,
    cli: `npx @velmlabs/unstuck-cli remote-browser --desktop "${safeName}"`,
  };
}

export function errorMessage(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}
