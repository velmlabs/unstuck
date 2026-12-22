import { useState } from 'react';
import type { UpdateStatus } from '../updates';

const RELEASES_URL = 'https://github.com/velmlabs/unstuck/releases';

/** Offers the restart when an update is ready. Everything before that happens quietly (Settings shows it). */
export function UpdateBanner({
  status,
  agentConnected,
  onInstall,
  onOpen,
}: {
  status: UpdateStatus | null;
  agentConnected: boolean;
  onInstall: () => Promise<void>;
  onOpen: (url: string) => void;
}) {
  const [later, setLater] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);

  if (status?.state === 'install_failed') {
    return (
      <div className="error-banner" role="alert">
        <strong>The update couldn&apos;t be installed.</strong> You can keep using this version, or install the new one by hand.{' '}
        <button type="button" className="btn btn-sm" onClick={() => onOpen(RELEASES_URL)}>
          Download it
        </button>
        <code className="error-detail">{status.detail}</code>
      </div>
    );
  }
  if (status?.state === 'installing') {
    return (
      <div className="connect-banner" role="status">
        <span>Updating to Unstuck {status.version}. It opens again by itself.</span>
      </div>
    );
  }
  if (status?.state !== 'ready' || later === status.version) return null;
  return (
    <>
      <div className="connect-banner" role="status">
        <span>
          <strong>Unstuck {status.version} is ready.</strong>{' '}
          {agentConnected ? 'You can restart when your agent is done.' : 'It installs when you restart or quit.'}
        </span>
        <span className="row">
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => setLater(status.version)}>
            Later
          </button>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={agentConnected}
            onClick={() => {
              setRefused(null);
              onInstall().catch((err) => setRefused(err instanceof Error ? err.message : String(err)));
            }}
          >
            Restart to update
          </button>
        </span>
      </div>
      {refused ? (
        <div className="error-banner" role="alert">
          {refused}
        </div>
      ) : null}
    </>
  );
}
