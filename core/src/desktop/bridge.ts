// Runtime-agnostic agent side of Unstuck Desktop's browser: CDP framing and human_check event delivery over an
// encrypted desktop connection (connect.ts).
import type { DesktopError, HumanCheck } from '@velmlabs/unstuck-protocol';
import { openDesktopConnection, type DesktopConnectOptions, type DesktopRef } from './connect';

export {
  DesktopBridgeError,
  formatDesktopError,
  isDesktopError,
  selectDesktop,
  type DesktopInfo,
  type DesktopRef,
} from './connect';

export interface DesktopHumanCheckEvent {
  check: HumanCheck;
  viewerUrl?: string;
}

export type DesktopBridgeOptions = Omit<DesktopConnectOptions, 'purpose'>;

export interface DesktopBridge {
  readonly desktop: DesktopRef;
  /** The desktop proved that it holds the device key. */
  readonly keyed: boolean;
  /** The key's four words, to compare with the desktop's device list; null without a key. */
  readonly words: string | null;
  sendCdp(message: string): void;
  onCdpMessage(handler: (message: string) => void): () => void;
  onHumanCheck(handler: (event: DesktopHumanCheckEvent) => void): () => void;
  onClose(handler: (error?: DesktopError, detail?: string) => void): () => void;
  close(): Promise<void>;
}

/** Opens a browser connection to the desktop (see openDesktopConnection) and returns an encrypted CDP bridge. */
export async function connectDesktopBridge(opts: DesktopBridgeOptions): Promise<DesktopBridge> {
  const conn = await openDesktopConnection({ ...opts, purpose: 'browser' });

  const cdpListeners = new Set<(message: string) => void>();
  const humanCheckListeners = new Set<(event: DesktopHumanCheckEvent) => void>();
  const closeListeners = new Set<(error?: DesktopError, detail?: string) => void>();
  let closed = false;

  const notifyClosed = (error?: DesktopError, detail?: string) => {
    if (closed) return;
    closed = true;
    for (const h of [...closeListeners]) h(error, detail);
  };

  conn.onMessage((plain) => {
    if (plain.k === 'cdp') {
      const text = JSON.stringify(plain.m);
      for (const h of [...cdpListeners]) h(text);
    } else if (plain.k === 'event') {
      const event: DesktopHumanCheckEvent = {
        check: plain.check,
        ...(plain.viewerUrl !== undefined ? { viewerUrl: plain.viewerUrl } : {}),
      };
      for (const h of [...humanCheckListeners]) h(event);
    }
  });
  // An open connection only ends with a wire error; the other codes come before any request.
  conn.onClose((e) => notifyClosed(e.code as DesktopError, e.detail));

  return {
    desktop: conn.desktop,
    keyed: conn.keyed,
    words: conn.words,

    sendCdp(message: string): void {
      if (closed) return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(message);
      } catch {
        return;
      }
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return;
      conn.send({ k: 'cdp', m: parsed }).catch(() => {}); // onClose reports a failure
    },

    onCdpMessage(handler) {
      cdpListeners.add(handler);
      return () => void cdpListeners.delete(handler);
    },

    onHumanCheck(handler) {
      humanCheckListeners.add(handler);
      return () => void humanCheckListeners.delete(handler);
    },

    onClose(handler) {
      closeListeners.add(handler);
      return () => void closeListeners.delete(handler);
    },

    async close(): Promise<void> {
      notifyClosed(undefined);
      conn.close();
    },
  };
}
