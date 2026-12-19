import { useState, type FormEvent } from 'react';

export interface OwnRelayProps {
  defaultComputerName: string;
  error: string | null;
  busy?: boolean;
  onPair: (params: { relayUrl: string; code: string; computerName: string }) => Promise<void>;
  onBack: () => void;
}

export function OwnRelay({ defaultComputerName, error, busy = false, onPair, onBack }: OwnRelayProps) {
  const [relayUrl, setRelayUrl] = useState('');
  const [code, setCode] = useState('');
  const [computerName, setComputerName] = useState(defaultComputerName);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (!relayUrl.trim() || !code.trim()) return;
    await onPair({
      relayUrl: relayUrl.trim(),
      code: code.trim(),
      computerName: computerName.trim() || defaultComputerName,
    });
  }

  return (
    <main className="auth-shell">
      <div className="card stack">
        <div>
          <h1 style={{ margin: '0 0 6px' }}>Use my own relay</h1>
          <p className="muted" style={{ margin: 0 }}>
            Pair this desktop with a self-hosted Unstuck relay.
          </p>
        </div>

        {error ? (
          <div className="error-banner" role="alert">
            {error}
          </div>
        ) : null}

        <form className="stack" onSubmit={(e) => void handleSubmit(e)}>
          <label className="stack" style={{ gap: 4 }}>
            <span>Relay URL</span>
            <input
              className="input"
              aria-label="Relay URL"
              placeholder="wss://relay.example.com"
              value={relayUrl}
              onChange={(e) => setRelayUrl(e.target.value)}
            />
          </label>

          <label className="stack" style={{ gap: 4 }}>
            <span>Pairing code</span>
            <input
              className="input"
              aria-label="Pairing code"
              placeholder="ABCD-1234"
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          </label>

          <label className="stack" style={{ gap: 4 }}>
            <span>Computer name</span>
            <input
              className="input"
              aria-label="Computer name"
              value={computerName}
              onChange={(e) => setComputerName(e.target.value)}
            />
          </label>

          <div className="row">
            <button type="submit" className="btn btn-primary" disabled={busy || !relayUrl.trim() || !code.trim()}>
              {busy ? 'Pairing…' : 'Connect relay'}
            </button>
            <button type="button" className="btn" onClick={onBack}>
              Back
            </button>
          </div>
        </form>
      </div>
    </main>
  );
}
