// What the page of a phone is doing with its folders. It outlives the page: the window in which the person chooses a
// folder stays open when they leave the page, and its answer must not be lost.
import type { FilesState } from './computer-use';
import type { CuStorageApi } from './cu-devices';

/** What an action was about: a part of the page, or the media folder with that path. */
export type StoragePart = 'share' | 'folder' | 'phone-name' | 'copy' | 'add' | { media: string };

export interface StorageWork {
  /** Rust has not answered yet. */
  working: boolean;
  /** Why it said no. */
  error: { on: StoragePart; text: string } | null;
  /** The folder that is offered first was refused, so there has to be a way to another one. */
  refused: boolean;
  /** The media folder that was looked at again. */
  checked: string | null;
  /** A copy was asked for when this was the last word about copies, and there was none since. */
  asked: { before: FilesState | null } | null;
}

export interface StorageStore {
  get(): StorageWork;
  set(change: Partial<StorageWork>): void;
  subscribe(listener: () => void): () => void;
  /** Reads the devices again for the page that is open now, if there is one. */
  refresh: (() => Promise<void>) | null;
}

const stores = new WeakMap<CuStorageApi, Map<string, StorageStore>>();

/** Always the same one for a phone. */
export function storageStore(api: CuStorageApi, id: string): StorageStore {
  let ofApi = stores.get(api);
  if (!ofApi) stores.set(api, (ofApi = new Map()));
  let store = ofApi.get(id);
  if (!store) ofApi.set(id, (store = createStore()));
  return store;
}

function createStore(): StorageStore {
  let work: StorageWork = { working: false, error: null, refused: false, checked: null, asked: null };
  const listeners = new Set<() => void>();
  return {
    get: () => work,
    set(change) {
      work = { ...work, ...change };
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    refresh: null,
  };
}
