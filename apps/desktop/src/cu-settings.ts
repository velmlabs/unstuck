// Settings of computer use, kept and checked by Rust (src-tauri/src/cu_settings.rs). The checks here only say earlier
// what Rust would refuse.
import type { TauriIpcDeps } from './bridge';
import type { Plan6App } from './plan6';

export interface ModelRef {
  api?: 'openai' | 'anthropic';
  url: string;
  model: string;
  /** The name of the model key, never the key. */
  key_env: string;
  price_in: number;
  price_out?: number;
}

export interface CuSettings {
  enabled: boolean;
  apps: string[];
  max_steps: number;
  max_dollars: number;
  planner: ModelRef;
  quick: ModelRef;
}

export interface CuSettingsApi {
  get(): Promise<CuSettings>;
  /** Starts the engine again when it is on. */
  set(next: CuSettings): Promise<void>;
  hasKey(name: string): Promise<boolean>;
  setKey(name: string, value: string): Promise<void>;
  /** Deletes the logs and pictures of all goals. */
  deleteRuns(): Promise<void>;
  /** Where they are. Without a phone's id: those of this computer. */
  runsFolder(phone?: string): Promise<string>;
}

export function createCuSettingsApi(invoke: TauriIpcDeps['invoke'], runsFolder: CuSettingsApi['runsFolder']): CuSettingsApi {
  return {
    get: () => invoke<CuSettings>('cu_get_settings'),
    set: (next) => invoke<void>('cu_set_settings', { next }),
    hasKey: (name) => invoke<boolean>('cu_has_model_key', { name }),
    setKey: (name, value) => invoke<void>('cu_set_model_key', { name, value }),
    deleteRuns: () => invoke<void>('cu_delete_runs'),
    runsFolder,
  };
}

/** Rust refuses these: in this app the agent could answer its own questions, and the others are no apps. */
const NOT_OFFERED = ['*', '(no app ticked yet)', 'unstuck', 'unstuck desktop', 'unstuck-desktop'];

export interface OfferedApp {
  name: string;
  ticked: boolean;
  commands: boolean;
}

/** The apps to tick from. A ticked one stays in the list when the engine does not name it, so that it can be unticked. */
export function offeredApps(found: Plan6App[], ticked: string[]): OfferedApp[] {
  const names = new Set([...found.map((app) => app.name), ...ticked]);
  return [...names]
    .filter((name) => !NOT_OFFERED.includes(name.trim().toLowerCase()))
    .sort((a, b) => a.localeCompare(b))
    .map((name) => ({
      name,
      ticked: ticked.includes(name),
      commands: found.some((app) => app.name === name && app.commands),
    }));
}

const ACCOUNT_PLACEHOLDER = '{CLOUDFLARE_ACCOUNT_ID}';

/** The Cloudflare account ID in the address of a model: empty while it is missing, null when the address needs none. */
export function accountIdOf(url: string): string | null {
  if (url.includes(ACCOUNT_PLACEHOLDER)) return '';
  return /^https:\/\/api\.cloudflare\.com\/client\/v4\/accounts\/([a-f0-9]{32})\//.exec(url)?.[1] ?? null;
}

export function withAccountId(url: string, id: string): string {
  return url.replace(accountIdOf(url) || ACCOUNT_PLACEHOLDER, id);
}

export const isAccountId = (id: string): boolean => /^[a-f0-9]{32}$/.test(id);
export const isModelKey = (value: string): boolean => /^[ -~]{1,512}$/.test(value);
export const isMaxSteps = (text: string): boolean => /^\d+$/.test(text) && Number(text) >= 1 && Number(text) <= 0xffffffff;
export const isMaxDollars = (text: string): boolean => text.trim() !== '' && Number.isFinite(Number(text)) && Number(text) > 0;
