// The devices that computer use can work on, kept by Rust (src-tauri/src/cu_devices.rs). What they say comes through
// `createCuHub` under the same id.
import type { TauriIpcDeps } from './bridge';
import type { CuState } from './computer-use';
import type { CuSettings, CuSettingsApi } from './cu-settings';

export interface CuDevice {
  /** `here`, or `phone-` and 8 hex digits. */
  id: string;
  kind: 'here' | 'phone';
  name: string;
  apps: string[];
  max_steps: number;
  max_dollars: number;
  enabled: boolean;
  /** Only of a phone, and only to show: Rust takes no folder from here. */
  storage?: CuStorage;
}

export interface CuStorage {
  /** `here` is the full path of the folder that is the same as `on_phone`. */
  shared: { on: boolean; here: string; on_phone: string; cloud: string | null; problem: string | null } | null;
  /**
   * `cloud` is the name of the service that keeps the folder in step with its servers. `problem` says why the folder is
   * not used now, such as when its drive is not connected.
   */
  media: { folder: string; cloud: string | null; problem: string | null }[];
}

/** The serial is only for `addPhone`: a phone that is added already comes without it. */
export type FoundPhone = FoundPhoneInfo & ({ added: false; serial: string } | { added: true });

interface FoundPhoneInfo {
  model: string;
  /** `unauthorized`: the person has to tap "Allow" on the phone. */
  state: 'ready' | 'unauthorized' | 'offline';
}

/** What this build has the programs for. */
export interface CuSupport {
  computer: boolean;
  phones: boolean;
}

export interface CuDevicesApi {
  /** This computer first. */
  list(): Promise<CuDevice[]>;
  support(): Promise<CuSupport>;
  /** `adb` is false when this computer has none. Can take 5 seconds. */
  findPhones(): Promise<{ adb: boolean; phones: FoundPhone[] }>;
  /** Whether the person has agreed to what is sent now to the model services from that kind of device. */
  consent(kind: CuDevice['kind']): Promise<boolean>;
  /** Only after the person has read that. Before it no phone can be added, and no goal starts. */
  giveConsent(kind: CuDevice['kind']): Promise<void>;
  /** Returns the id of the new device, which is on and has no apps yet. */
  addPhone(serial: string, name: string): Promise<string>;
  /** Starts the engine of the device again when it is on. */
  change(device: CuDevice): Promise<void>;
  /** Deletes the logs and pictures of all goals on that device. */
  deleteRuns(id: string): Promise<void>;
  /** Also ends a goal there, and deletes its logs and pictures. Not for `here`. */
  remove(id: string): Promise<void>;
}

export function createCuDevicesApi(invoke: TauriIpcDeps['invoke']): CuDevicesApi {
  return {
    list: () => invoke<CuDevice[]>('cu_devices'),
    support: () => invoke<CuSupport>('cu_support'),
    findPhones: () => invoke<{ adb: boolean; phones: FoundPhone[] }>('cu_find_phones'),
    consent: (kind) => invoke<boolean>('cu_consent', { kind }),
    giveConsent: (kind) => invoke<void>('cu_give_consent', { kind }),
    addPhone: (serial, name) => invoke<string>('cu_add_phone', { serial, name }),
    change: (device) => invoke<void>('cu_change_device', { device }),
    deleteRuns: (device) => invoke<void>('cu_delete_runs', { device }),
    remove: (id) => invoke<void>('cu_remove_device', { id }),
  };
}

/** Changes some of what Rust keeps about a device now. */
export async function changeDevice(devices: CuDevicesApi, id: string, next: Partial<CuDevice>): Promise<void> {
  await devices.change({ ...(await findDevice(devices, id)), ...next });
}

async function findDevice(devices: CuDevicesApi, id: string): Promise<CuDevice> {
  const device = (await devices.list()).find((d) => d.id === id);
  if (!device) throw new Error('There is no such device.');
  return device;
}

/** The settings of a phone in the form of those of this computer: its own apps and limits, and the shared models. */
export function phoneSettingsApi(id: string, shared: CuSettingsApi, devices: CuDevicesApi): CuSettingsApi {
  /** The models as they were last read: only what the person changed since then is sent. */
  let models = '';
  const modelsOf = ({ planner, quick }: Pick<CuSettings, 'planner' | 'quick'>) => JSON.stringify([planner, quick]);
  return {
    ...shared,
    async get() {
      const [settings, { enabled, apps, max_steps, max_dollars }] = await Promise.all([shared.get(), findDevice(devices, id)]);
      models = modelsOf(settings);
      return { ...settings, enabled, apps, max_steps, max_dollars };
    },
    async set({ planner, quick, enabled, apps, max_steps, max_dollars }) {
      if (modelsOf({ planner, quick }) !== models) {
        // The phones that are on start again with them.
        await shared.set({ ...(await shared.get()), planner, quick });
      } else {
        await changeDevice(devices, id, { enabled, apps, max_steps, max_dollars });
      }
    },
    deleteRuns: () => devices.deleteRuns(id),
    runsFolder: () => shared.runsFolder(id),
  };
}

export type CuDeviceLabel = 'Ready' | 'Working' | 'Needs you' | 'Paused' | 'Taken over' | 'Off' | 'Not connected' | 'Not available';

/** The state of a device in words. */
export function deviceLabel(enabled: boolean, { status, question, takeover, goalSent }: CuState): CuDeviceLabel {
  if (question) return 'Needs you';
  if (!enabled && !goalSent && !status?.goal) return 'Off';
  if (!status || status.state === 'offline') return 'Not connected';
  if (takeover) return 'Taken over';
  if (status.paused && (status.goal || goalSent)) return 'Paused';
  if (status.state === 'needs_you') return 'Needs you';
  return status.goal || goalSent ? 'Working' : 'Ready';
}

/** The device to show first: one that needs the person, else one with a goal, else the last one, else the first. */
export function deviceToOpen(devices: CuDevice[], labelOf: (device: CuDevice) => CuDeviceLabel, last: string | null): string | undefined {
  const withLabel = (...labels: CuDeviceLabel[]) => devices.find((d) => labels.includes(labelOf(d)));
  const device = withLabel('Needs you') ?? withLabel('Working', 'Paused', 'Taken over') ?? devices.find((d) => d.id === last) ?? devices[0];
  return device?.id;
}

/** Rust checks this too. */
export function isNameTaken(name: string, others: string[]): boolean {
  return others.some((other) => other.toLowerCase() === name.trim().toLowerCase());
}

export const NAME_TAKEN = 'Another device has this name. Choose another one.';

/** The model, with a number when another device has that name. */
export function suggestName(model: string, others: string[]): string {
  let name = model;
  for (let n = 2; isNameTaken(name, others); n += 1) name = `${model} ${n}`;
  return name;
}
