import type { invoke as tauriInvoke } from '@tauri-apps/api/core';
import type { listen as tauriListen } from '@tauri-apps/api/event';

/** Mirrors `UpdateStatus` in src-tauri/src/updates.rs. */
export type UpdateStatus = { current: string } & (
  | { state: 'off' | 'idle' | 'checking' | 'latest' }
  | { state: 'downloading' | 'ready' | 'installing'; version: string }
  | { state: 'check_failed' | 'install_failed'; detail: string }
);

/** Rust looks for updates and downloads them by itself; the window shows them and asks for the restart. */
export interface Updates {
  status: () => Promise<UpdateStatus>;
  check: () => Promise<void>;
  install: () => Promise<void>;
  subscribe: (handler: (status: UpdateStatus) => void) => Promise<() => void>;
}

export function createTauriUpdates({ invoke, listen }: { invoke: typeof tauriInvoke; listen: typeof tauriListen }): Updates {
  return {
    status: () => invoke<UpdateStatus>('update_status'),
    check: () => invoke<void>('update_check'),
    install: () => invoke<void>('update_install'),
    subscribe: (handler) => listen<UpdateStatus>('update', (e) => handler(e.payload)),
  };
}
