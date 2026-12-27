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

/** The service that keeps a folder in step with its servers. */
interface InCloud {
  cloud: string | null;
  /** It is only likely. */
  cloud_maybe: boolean;
}

export interface SharedFolder extends InCloud {
  on: boolean;
  /** The full path of the folder that is the same as `on_phone`. */
  here: string;
  on_phone: string;
  /** Why it is not copied now, such as when its drive is not connected. */
  problem: string | null;
}

export interface MediaFolder extends InCloud {
  folder: string;
  /** Why the agent cannot choose from it now. */
  problem: string | null;
}

export interface CuStorage {
  /** Null until the person has turned it on or chosen a folder once. */
  shared: SharedFolder | null;
  media: MediaFolder[];
}

/**
 * The folders of a phone. No path is ever sent: Rust opens the windows of the system for that. False means that nothing
 * was saved, since the person closed such a window. An error is for the person and can hold a path: never log it.
 */
export interface CuStorageApi {
  share(id: string, on: boolean): Promise<boolean>;
  chooseShared(id: string): Promise<boolean>;
  /** The name of the shared folder on the phone. */
  setPhoneFolder(id: string, name: string): Promise<boolean>;
  openShared(id: string): Promise<void>;
  /** How it goes comes as `files` events. */
  copyNow(id: string): Promise<void>;
  /** Whether the person has agreed to what is sent of media folders. */
  mediaConsent(): Promise<boolean>;
  giveMediaConsent(): Promise<void>;
  addMedia(id: string): Promise<boolean>;
  /** `folder` is the one that the page shows at `index`, only to compare. */
  removeMedia(id: string, index: number, folder: string): Promise<void>;
  /** Looks at the media folders again. True when the engine starts again with others. */
  checkAgain(id: string): Promise<boolean>;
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
  /** False when adb says that the phone is not connected, true also when nobody can tell. Can take 5 seconds. */
  phoneAnswers(id: string): Promise<boolean>;
  /** Whether the person has agreed to what is sent now to the model services from that kind of device. */
  consent(kind: CuDevice['kind']): Promise<boolean>;
  /** Only after the person has read that. Before it no phone can be added, and no goal starts. */
  giveConsent(kind: CuDevice['kind']): Promise<void>;
  /** Returns the id of the new device, which is on and has no apps yet. */
  addPhone(serial: string, name: string): Promise<string>;
  /** Starts the engine of the device again when it is on. */
  change(device: Omit<CuDevice, 'storage'>): Promise<void>;
  /** Deletes the logs and pictures of all goals on that device. */
  deleteRuns(id: string): Promise<void>;
  /** Also ends a goal there, and deletes its logs and pictures. Not for `here`. */
  remove(id: string): Promise<void>;
  storage: CuStorageApi;
}

export function createCuDevicesApi(invoke: TauriIpcDeps['invoke']): CuDevicesApi {
  return {
    list: () => invoke<CuDevice[]>('cu_devices'),
    support: () => invoke<CuSupport>('cu_support'),
    findPhones: () => invoke<{ adb: boolean; phones: FoundPhone[] }>('cu_find_phones'),
    phoneAnswers: (id) => invoke<boolean>('cu_phone_answers', { device: id }),
    consent: (kind) => invoke<boolean>('cu_consent', { kind }),
    giveConsent: (kind) => invoke<void>('cu_give_consent', { kind }),
    addPhone: (serial, name) => invoke<string>('cu_add_phone', { serial, name }),
    change: (device) => invoke<void>('cu_change_device', { device }),
    deleteRuns: (device) => invoke<void>('cu_delete_runs', { device }),
    remove: (id) => invoke<void>('cu_remove_device', { id }),
    storage: {
      share: (device, on) => invoke<boolean>('cu_storage_share', { device, on }),
      chooseShared: (device) => invoke<boolean>('cu_storage_choose_shared', { device }),
      setPhoneFolder: (device, name) => invoke<boolean>('cu_storage_phone_folder', { device, name }),
      openShared: (device) => invoke<void>('cu_storage_open_shared', { device }),
      copyNow: (device) => invoke<void>('cu_storage_copy_now', { device }),
      mediaConsent: () => invoke<boolean>('cu_storage_media_consent'),
      giveMediaConsent: () => invoke<void>('cu_storage_give_media_consent'),
      addMedia: (device) => invoke<boolean>('cu_storage_add_media', { device }),
      removeMedia: (device, index, folder) => invoke<void>('cu_storage_remove_media', { device, index, folder }),
      checkAgain: (device) => invoke<boolean>('cu_storage_check_again', { device }),
    },
  };
}

/** Changes some of a device. Its folders stay here: Rust takes none from a page. */
export async function changeDevice(devices: CuDevicesApi, { storage: _, ...device }: CuDevice, next: Partial<Omit<CuDevice, 'storage'>>): Promise<void> {
  await devices.change({ ...device, ...next });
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
        await changeDevice(devices, await findDevice(devices, id), { enabled, apps, max_steps, max_dollars });
      }
    },
    deleteRuns: () => devices.deleteRuns(id),
    runsFolder: () => shared.runsFolder(id),
  };
}

export type CuDeviceLabel = 'Ready' | 'Getting ready' | 'Working' | 'Needs you' | 'Paused' | 'Taken over' | 'Off' | 'Not connected' | 'Not available';

/** The state of a device in words. */
export function deviceLabel(enabled: boolean, { status, question, takeover, goalSent }: CuState): CuDeviceLabel {
  if (question) return 'Needs you';
  if (!enabled && !goalSent && !status?.goal) return 'Off';
  // The engine starts again before a goal when other media folders can be used.
  if (!status || status.state === 'offline') return goalSent || status?.goal ? 'Getting ready' : 'Not connected';
  if (takeover) return 'Taken over';
  if (status.paused && (status.goal || goalSent)) return 'Paused';
  if (status.state === 'needs_you') return 'Needs you';
  return status.goal || goalSent ? 'Working' : 'Ready';
}

/** The device to show first: one that needs the person, else one with a goal, else the last one, else the first. */
export function deviceToOpen(devices: CuDevice[], labelOf: (device: CuDevice) => CuDeviceLabel, last: string | null): string | undefined {
  const withLabel = (...labels: CuDeviceLabel[]) => devices.find((d) => labels.includes(labelOf(d)));
  const device = withLabel('Needs you') ?? withLabel('Working', 'Getting ready', 'Paused', 'Taken over') ?? devices.find((d) => d.id === last) ?? devices[0];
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
