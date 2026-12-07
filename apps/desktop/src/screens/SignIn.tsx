import { useState, type FormEvent } from 'react';
import type { PkceSession } from '../auth';

export interface SignInProps {
  computerName: string;
  pendingPkce: PkceSession | null;
  error: string | null;
  busy?: boolean;
  onStartCloudSignIn: () => Promise<void>;
  onSubmitShortCode: (code: string) => Promise<void>;
  onUseOwnRelay: () => void;
}

export function SignIn({
  computerName,
  pendingPkce,
  error,
  busy = false,
  onStartCloudSignIn,
  onSubmitShortCode,
  onUseOwnRelay,
}: SignInProps) {
  const [showCodeForm, setShowCodeForm] = useState(false);
  const [shortCode, setShortCode] = useState('');

  async function handleCodeSubmit(e: FormEvent) {
    e.preventDefault();
    if (!shortCode.trim()) return;
    await onSubmitShortCode(shortCode.trim());
  }

  return (
    <main className="auth-shell">
      <div className="card stack">
        <div>
          <h1 style={{ margin: '0 0 6px' }}>Unstuck Desktop</h1>
          <p className="muted" style={{ margin: 0 }}>
            Connect <strong>{computerName}</strong> so your agents can use your browser safely.
          </p>
        </div>

        {error ? (
          <div className="error-banner" role="alert">
            {error}
          </div>
        ) : null}

        <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void onStartCloudSignIn()}>
          {busy ? 'Opening browser…' : 'Sign in with Unstuck'}
        </button>

        {pendingPkce ? (
          <p className="muted" style={{ margin: 0, fontSize: 12 }}>
            Waiting for browser callback… If your browser did not redirect back, enter the 8-letter code shown in the browser.
          </p>
        ) : null}

        {!showCodeForm ? (
          <button type="button" className="btn" onClick={() => setShowCodeForm(true)}>
            Enter a code instead
          </button>
        ) : (
          <form className="stack" onSubmit={(e) => void handleCodeSubmit(e)}>
            <label className="stack" style={{ gap: 4 }}>
              <span>Short sign-in code</span>
              <input
                className="input"
                aria-label="Short sign-in code"
                placeholder="ABCD-EFGH"
                value={shortCode}
                onChange={(e) => setShortCode(e.target.value)}
              />
            </label>
            <div className="row">
              <button type="submit" className="btn btn-primary" disabled={busy || !shortCode.trim()}>
                Verify code
              </button>
              <button type="button" className="btn" onClick={() => setShowCodeForm(false)}>
                Cancel
              </button>
            </div>
          </form>
        )}

        <hr style={{ border: 0, borderTop: '1px solid var(--color-muted)', width: '100%' }} />

        <button type="button" className="btn" onClick={onUseOwnRelay}>
          Use my own relay
        </button>
      </div>
    </main>
  );
}
