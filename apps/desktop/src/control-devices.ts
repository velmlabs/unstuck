// The devices that may control this computer, kept by Rust (src-tauri/src/devices.rs).
import type { TauriIpcDeps } from './bridge';

export interface ControlDevice {
  id: string;
  name: string;
  /** `kind` and `words` are null while the key can't be read. The device is not accepted then. */
  kind: 'phone' | 'agent' | null;
  words: string | null;
  createdAt: number;
  lastUsedAt: number | null;
  /** It has a connection to this computer now. */
  connected: boolean;
}

/** `line` holds the key. Only for the screen, and only once: never store or log it. */
export interface NewAgent {
  device: ControlDevice;
  line: string;
}

export interface OnlyKeyed {
  /** Whether agents without a device key are refused, as it is enforced now. */
  on: boolean;
  /** It is on because the settings file was damaged. */
  afterDamage: boolean;
}

export interface ControlDevicesApi {
  list(): Promise<ControlDevice[]>;
  addAgent(name: string): Promise<NewAgent>;
  /** The device is out also when this fails; the error then says what is left of it. */
  remove(id: string): Promise<void>;
  onlyKeyed(): Promise<OnlyKeyed>;
  setOnlyKeyed(on: boolean): Promise<void>;
  onChange(handler: () => void): Promise<() => void>;
}

export function createControlDevicesApi({ invoke, listen }: TauriIpcDeps): ControlDevicesApi {
  return {
    list: () => invoke<ControlDevice[]>('devices_list'),
    addAgent: (name) => invoke<NewAgent>('devices_add_agent', { name }),
    remove: (id) => invoke<void>('devices_remove', { id }),
    onlyKeyed: () => invoke<OnlyKeyed>('devices_only_keyed'),
    setOnlyKeyed: (on) => invoke<void>('devices_set_only_keyed', { on }),
    onChange: (handler) => listen('devices-changed', () => handler()),
  };
}
