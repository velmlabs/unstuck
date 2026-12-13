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
    <div className="auth-shell">
      <section className="card stack">
        <div>
          <h1 style={{ margin: '0 0 6px', fontSize: 20 }}>Unstuck Desktop</h1>
          <p className="muted" style={{ margin: 0 }}>
            Connect <strong>{computerName}</strong> so your agents can run in your browser safely and you can manage everything from one place.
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
              <span style={{ fontSize: 12.5, fontWeight: 500 }}>Short sign-in code</span>
              <input
                className="input mono"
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

        <hr style={{ border: 0, borderTop: '1px solid var(--color-border)', width: '100%', margin: '2px 0' }} />

        <div className="between">
          <span className="muted" style={{ fontSize: 12 }}>
            Running your own relay?
          </span>
          <button type="button" className="btn btn-sm" onClick={onUseOwnRelay}>
            Use my own relay
          </button>
        </div>
      </section>

      <aside className="card stack">
        <div>
          <h2 className="card-title">Central Command Hub</h2>
          <p className="card-subtitle">What you can inspect and control once connected</p>
        </div>
        <ul className="feature-list">
          <li className="feature-item">
            <span className="status-dot status-dot-ready" style={{ marginTop: 6 }} />
            <div>
              <strong style={{ fontSize: 13 }}>Isolated Browser Profiles</strong>
              <div className="muted" style={{ fontSize: 12 }}>
                Keep agent Chrome profiles separate from your personal browser, inspect signed-in sites, and clear cookies per domain.
              </div>
            </div>
          </li>
          <li className="feature-item">
            <span className="status-dot status-dot-needs_you" style={{ marginTop: 6 }} />
            <div>
              <strong style={{ fontSize: 13 }}>Live Cross-Agent Inbox</strong>
              <div className="muted" style={{ fontSize: 12 }}>
                See waiting approvals and human-in-the-loop prompts across all agents, and open takeovers in an origin-locked viewer.
              </div>
            </div>
          </li>
          <li className="feature-item">
            <span className="status-dot status-dot-agent" style={{ marginTop: 6 }} />
            <div>
              <strong style={{ fontSize: 13 }}>History, API Keys, Devices &amp; Billing</strong>
              <div className="muted" style={{ fontSize: 12 }}>
                Monitor 30-day takeover history, rotate API keys, pair phones, and track monthly relay bandwidth and credits.
              </div>
            </div>
          </li>
        </ul>
      </aside>
    </div>
  );
}
