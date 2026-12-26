// What a page has to know about the window it is in.
import { createContext, useContext, useEffect, useState, useSyncExternalStore } from 'react';
import type { listen as tauriListen } from '@tauri-apps/api/event';
import type { TauriIpcDeps } from './bridge';

/** Listens as one window. A listener without a target also hears what Rust sends to another window. */
export function listenAs(label: string, listen: typeof tauriListen): TauriIpcDeps['listen'] {
  return (event, handler) => listen(event, handler, { target: label });
}

/** Whether the person can see the window: it is not in the tray, not minimised and not covered by the system. */
export interface WindowSeen {
  get(): boolean;
  subscribe(listener: () => void): () => void;
}

/** Both Rust and the document have to say so: on Windows the document does not hear that its window was hidden. */
export function createWindowSeen(deps?: TauriIpcDeps): WindowSeen {
  let shown = true;
  let heard = 0;
  const listeners = new Set<() => void>();
  const tell = () => listeners.forEach((listener) => listener());

  function take(value: unknown): void {
    if (typeof value !== 'boolean') return;
    heard += 1;
    shown = value;
    tell();
  }

  async function ask(): Promise<void> {
    const before = heard;
    const value = await deps?.invoke('window_seen').catch(() => undefined);
    // What Rust said in the meantime is newer.
    if (before === heard) take(value);
  }

  void deps
    ?.listen('window-seen', (event) => take(event.payload))
    .catch(() => undefined)
    .then(ask);
  document.addEventListener('visibilitychange', () => {
    tell();
    if (!document.hidden) void ask();
  });

  return {
    get: () => shown && !document.hidden,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

export const WindowSeenContext = createContext<WindowSeen>(createWindowSeen());

export function useWindowSeen(): boolean {
  const seen = useContext(WindowSeenContext);
  return useSyncExternalStore(seen.subscribe, seen.get);
}

/** Whether the keyboard writes in this window. */
export function useWindowFocused(): boolean {
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const gain = () => setFocused(true);
    const lose = () => setFocused(false);
    window.addEventListener('focus', gain);
    window.addEventListener('blur', lose);
    return () => {
      window.removeEventListener('focus', gain);
      window.removeEventListener('blur', lose);
    };
  }, []);
  return focused;
}

/** When something slow has ended: the focus is on nothing, or still at `area`. The person may be somewhere else by then. */
export function mayMoveFocus(area: Element | null): boolean {
  const active = document.activeElement;
  // Around it is the page, or what a click focuses instead of a button on a Mac.
  return !active || active === document.body || Boolean(area && (area.contains(active) || active.contains(area)));
}
