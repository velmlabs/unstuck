// The devices that computer use can work on, kept by Rust (src-tauri/src/cu_devices.rs). What they say comes through
// `createCuHub` under the same id.
import type { TauriIpcDeps } from './bridge';

export interface CuDevice {
  /** `here`, or `phone-` and 8 hex digits. */
  id: string;
  kind: 'here' | 'phone';
  name: string;
  apps: string[];
  max_steps: number;
  max_dollars: number;
  enabled: boolean;
}

/** The serial is only for `addPhone`: a phone that is added already comes without it. */
export type FoundPhone = FoundPhoneInfo & ({ added: false; serial: string } | { added: true });

interface FoundPhoneInfo {
  model: string;
  /** `unauthorized`: the person has to tap "Allow" on the phone. */
  state: 'ready' | 'unauthorized' | 'offline';
}

export interface CuDevicesApi {
  /** This computer first. */
  list(): Promise<CuDevice[]>;
  /** `adb` is false when this computer has none. Can take 5 seconds. */
  findPhones(): Promise<{ adb: boolean; phones: FoundPhone[] }>;
  /** Whether the person has agreed that text and pictures of a phone's screen go to the model service. */
  phoneConsent(): Promise<boolean>;
  /** Only after the person has read that. Before it no phone can be added. */
  givePhoneConsent(): Promise<void>;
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
    findPhones: () => invoke<{ adb: boolean; phones: FoundPhone[] }>('cu_find_phones'),
    phoneConsent: () => invoke<boolean>('cu_phone_consent'),
    givePhoneConsent: () => invoke<void>('cu_give_phone_consent'),
    addPhone: (serial, name) => invoke<string>('cu_add_phone', { serial, name }),
    change: (device) => invoke<void>('cu_change_device', { device }),
    deleteRuns: (device) => invoke<void>('cu_delete_runs', { device }),
    remove: (id) => invoke<void>('cu_remove_device', { id }),
  };
}
