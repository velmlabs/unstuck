import { useState, type FormEvent } from 'react';
import { CLOUD_ORIGIN, type PkceSession } from '../auth';
import { isMac } from '../platform';
import type { HubTab } from '../state';

export interface SignInProps {
  computerName: string;
  pendingPkce: PkceSession | null;
  error: string | null;
  busy?: boolean;
  profileCount?: number;
  cloudOrigin?: string;
  onNavigate?: (tab: HubTab) => void;
  onStartCloudSignIn: () => Promise<void>;
  onSubmitShortCode: (code: string) => Promise<void>;
  onUseOwnRelay: () => void;
}

export function SignIn({
  computerName,
  pendingPkce,
  error,
  busy = false,
  profileCount = 0,
  cloudOrigin = CLOUD_ORIGIN,
  onNavigate,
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
    <div className="stack">
      {/* Full-width desktop connect hero */}
      <section className="connect-hero">
        <div className="stack" style={{ gap: 12 }}>
          <div className="row" style={{ gap: 8 }}>
            <span className="badge badge-offline">
              <span className="status-dot status-dot-offline" aria-hidden="true" />
              Ready to connect
            </span>
            <span className="mono muted">{cloudOrigin}</span>
          </div>

          <div>
            <h1 style={{ margin: '0 0 6px', fontSize: 22, letterSpacing: '-0.02em' }}>
              Connect {computerName} to Unstuck
            </h1>
            <p className="muted" style={{ margin: 0, maxWidth: 540 }}>
              Link this computer so your agents can run in isolated browser profiles where your accounts live, while you
              approve every connection and manage keys, history, inbox alerts, and billing from one desktop hub.
            </p>
          </div>

          <div className="connect-steps" aria-label="Sign-in steps">
            <span className="connect-step">
              <span className="connect-step-num">1</span>
              Sign in in browser
            </span>
            <span className="connect-step">
              <span className="connect-step-num">2</span>
              Approve this computer
            </span>
            <span className="connect-step">
              <span className="connect-step-num">3</span>
              End-to-end encrypted relay
            </span>
          </div>
        </div>

        <div className="connect-hero-actions">
          {error ? (
            <div className="error-banner" role="alert">
              {error}
            </div>
          ) : null}

          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void onStartCloudSignIn()}>
            {busy ? 'Opening browser…' : 'Sign in with Unstuck'}
          </button>

          {isMac() && !pendingPkce ? (
            <p className="muted" style={{ margin: 0, fontSize: 12 }}>
              Updated from version 0.1.7 or earlier? Sign in once more. Unstuck no longer uses the macOS keychain, so updates
              stop asking for your password.
            </p>
          ) : null}

          {pendingPkce ? (
            <p className="muted" style={{ margin: 0, fontSize: 12 }}>
              Waiting for browser callback… If your browser did not redirect back, enter the 8-letter code shown in the
              browser.
            </p>
          ) : null}

          {!showCodeForm ? (
            <div className="row" style={{ gap: 8 }}>
              <button type="button" className="btn btn-sm" style={{ flex: 1 }} onClick={() => setShowCodeForm(true)}>
                Enter a code instead
              </button>
              <button type="button" className="btn btn-sm" style={{ flex: 1 }} onClick={onUseOwnRelay}>
                Use my own relay
              </button>
            </div>
          ) : (
            <form className="stack" style={{ gap: 8 }} onSubmit={(e) => void handleCodeSubmit(e)}>
              <label className="stack" style={{ gap: 4 }}>
                <span style={{ fontSize: 12, fontWeight: 500 }}>Short sign-in code</span>
                <input
                  className="input mono"
                  aria-label="Short sign-in code"
                  placeholder="ABCD-EFGH"
                  value={shortCode}
                  onChange={(e) => setShortCode(e.target.value)}
                />
              </label>
              <div className="row" style={{ gap: 8 }}>
                <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !shortCode.trim()}>
                  Verify code
                </button>
                <button type="button" className="btn btn-sm" onClick={() => setShowCodeForm(false)}>
                  Cancel
                </button>
                <button type="button" className="btn btn-ghost btn-sm" onClick={onUseOwnRelay}>
                  Use my own relay
                </button>
              </div>
            </form>
          )}
        </div>
      </section>

      {/* Local host & environment visibility strip */}
      <div className="kpi-grid">
        <div className="kpi-card">
          <div className="between">
            <span className="kpi-label">This computer</span>
            {onNavigate ? (
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => onNavigate('settings')}>
                Rename
              </button>
            ) : null}
          </div>
          <div className="kpi-value" style={{ fontSize: 17 }}>
            {computerName}
          </div>
          <span className="kpi-sub">Shown to agents &amp; dashboard</span>
        </div>

        <div className="kpi-card">
          <span className="kpi-label">Cloud endpoint</span>
          <div className="kpi-value mono" style={{ fontSize: 14, paddingTop: 3 }}>
            {cloudOrigin.replace(/^https?:\/\//, '')}
          </div>
          <span className="kpi-sub">PKCE browser sign-in</span>
        </div>

        <div className="kpi-card">
          <div className="between">
            <span className="kpi-label">Browser profiles</span>
            {onNavigate ? (
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => onNavigate('browsers')}>
                Manage
              </button>
            ) : null}
          </div>
          <div className="kpi-value">{profileCount}</div>
          <span className="kpi-sub">Isolated from personal Chrome</span>
        </div>

        <div className="kpi-card">
          <span className="kpi-label">Security</span>
          <div className="kpi-value" style={{ fontSize: 17 }}>
            P-256 E2EE
          </div>
          <span className="kpi-sub">Keys stay on this computer</span>
        </div>
      </div>

      {/* Equal-height 3-column capability overview */}
      <div className="capability-grid">
        <div className="capability-card">
          <div className="row" style={{ gap: 8 }}>
            <span className="status-dot status-dot-ready" aria-hidden="true" />
            <strong style={{ fontSize: 13.5 }}>Isolated Browser Profiles</strong>
          </div>
          <p className="muted" style={{ margin: 0, fontSize: 12.5 }}>
            Keep agent Chrome profiles completely separate from your personal browser, view active tabs, inspect
            signed-in sites, and clear cookies per domain.
          </p>
        </div>

        <div className="capability-card">
          <div className="row" style={{ gap: 8 }}>
            <span className="status-dot status-dot-needs_you" aria-hidden="true" />
            <strong style={{ fontSize: 13.5 }}>Live Cross-Agent Inbox</strong>
          </div>
          <p className="muted" style={{ margin: 0, fontSize: 12.5 }}>
            Receive sealed takeover alerts and human-in-the-loop prompts across all your agents, and open sessions in an
            origin-locked desktop viewer.
          </p>
        </div>

        <div className="capability-card">
          <div className="row" style={{ gap: 8 }}>
            <span className="status-dot status-dot-agent" aria-hidden="true" />
            <strong style={{ fontSize: 13.5 }}>Full Account Management</strong>
          </div>
          <p className="muted" style={{ margin: 0, fontSize: 12.5 }}>
            Inspect 30-day takeover history, create and revoke API keys, pair mobile devices, and monitor monthly relay
            bandwidth and credits.
          </p>
        </div>
      </div>
    </div>
  );
}
