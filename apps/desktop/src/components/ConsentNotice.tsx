import { useEffect, useSyncExternalStore } from 'react';
import type { CuBridge } from '../computer-use';

export interface ConsentNoticeProps {
  bridge: CuBridge;
  onNotify?: (title: string, body: string) => Promise<void>;
  /** Shows the page of this computer, with the text and the box to agree. */
  onOpen: () => void;
}

/** A goal of another device did not start, and only the person can change that. Said once until they agreed. */
export function ConsentNotice({ bridge, onNotify, onOpen }: ConsentNoticeProps) {
  const needed = useSyncExternalStore(bridge.subscribe, () => bridge.getState().consentNeeded);
  const isNews = needed !== null && !needed.seen;

  useEffect(() => {
    if (isNews) void onNotify?.('A goal did not start', 'Computer use needs your yes first. Open Unstuck to read what is sent.');
  }, [isNews, onNotify]);

  if (!isNews) return null;
  return (
    <div className="connect-banner" role="status" aria-label="Computer use needs your yes">
      <span>
        A goal of <bdi>{needed.name ?? 'another device'}</bdi> did not start. In this version more is sent to the model services than you agreed to.
      </span>
      <button
        type="button"
        className="btn btn-primary btn-sm"
        onClick={() => {
          bridge.consentSeen();
          onOpen();
        }}
      >
        Read and agree
      </button>
    </div>
  );
}
