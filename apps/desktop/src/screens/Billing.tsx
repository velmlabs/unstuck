import { useCallback, useEffect, useState } from 'react';
import type { CloudApi, CloudBilling, CloudPlan } from '../cloud-api';
import { errorMessage } from '../state';

export interface BillingProps {
  cloudApi: CloudApi;
  openExternal: (url: string) => Promise<void>;
}

const BYTES_PER_GB = 1024 * 1024 * 1024;

function formatGb(bytes: number): string {
  const gb = bytes / BYTES_PER_GB;
  return gb >= 10 || Number.isInteger(gb) ? `${Math.round(gb)} GB` : `${gb.toFixed(2)} GB`;
}

export function Billing({ cloudApi, openExternal }: BillingProps) {
  const [billing, setBilling] = useState<CloudBilling | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setBilling(await cloudApi.getBilling());
      setError(null);
    } catch (err) {
      setError(errorMessage(err, 'Failed to load billing'));
    }
  }, [cloudApi]);

  useEffect(() => {
    void refresh();
    const onFocus = () => {
      void refresh();
    };
    window.addEventListener('focus', onFocus);
    return () => {
      window.removeEventListener('focus', onFocus);
    };
  }, [refresh]);

  async function openPolar(getUrl: () => Promise<string | null>, fallback: string) {
    setError(null);
    try {
      const url = await getUrl();
      if (url) await openExternal(url);
    } catch (err) {
      setError(errorMessage(err, fallback));
    }
  }

  const handleCheckout = (pack: 'p500' | 'p2500') => openPolar(() => cloudApi.startCheckout(pack), 'Checkout failed');
  const handlePlan = (plan: CloudPlan) => openPolar(() => cloudApi.startPlanCheckout(plan), 'Plan checkout failed');
  const handlePortal = () => openPolar(() => cloudApi.getPortalUrl(), 'Could not open billing portal');

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>Billing</h1>

      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}

      {billing ? (
        <>
          <div className="kpi-grid">
            <div className="kpi-card">
              <span className="kpi-label">Free takeovers and runs ({billing.month})</span>
              <div className="kpi-value">
                {billing.freeUsed} / {billing.freeLimit}
              </div>
              <div className="progress-track">
                <div
                  className={`progress-fill${billing.freeLimit > 0 && billing.freeUsed / billing.freeLimit >= 0.85 ? ' warn' : ''}`}
                  style={{ width: `${billing.freeLimit > 0 ? Math.min(100, (billing.freeUsed / billing.freeLimit) * 100) : 0}%` }}
                />
              </div>
            </div>

            <div className="kpi-card">
              <span className="kpi-label">Credits balance</span>
              <div className="kpi-value">{billing.credits}</div>
              <span className="kpi-sub">Used after monthly free tier</span>
            </div>

            {billing.relayUsage ? (
              <div className="kpi-card">
                <span className="kpi-label">Monthly relay usage</span>
                <div className="kpi-value" style={{ fontSize: 19 }}>
                  {formatGb(billing.relayUsage.bytes)} / {formatGb(billing.relayUsage.capBytes)}
                </div>
                <div className="progress-track">
                  <div
                    className={`progress-fill${billing.relayUsage.capBytes > 0 && billing.relayUsage.bytes / billing.relayUsage.capBytes >= 0.85 ? ' warn' : ''}`}
                    style={{
                      width: `${billing.relayUsage.capBytes > 0 ? Math.min(100, (billing.relayUsage.bytes / billing.relayUsage.capBytes) * 100) : 0}%`,
                    }}
                  />
                </div>
              </div>
            ) : null}
          </div>

          <section className="card stack">
            <div className="card-header" style={{ marginBottom: 0 }}>
              <div>
                <h2 className="card-title">Top up credits</h2>
                <p className="card-subtitle">Opens Polar checkout in your system browser</p>
              </div>
            </div>
            <div className="row">
              <button type="button" className="btn btn-primary" onClick={() => void handleCheckout('p500')}>
                Buy 500 credits
              </button>
              <button type="button" className="btn" onClick={() => void handleCheckout('p2500')}>
                Buy 2,500 credits
              </button>
            </div>
          </section>

          <section className="card stack">
            <h2 style={{ margin: 0, fontSize: 15 }}>Email-alert subscription</h2>
            <div>
              Plan: <strong>{billing.plan ?? 'None'}</strong>
              {billing.subscriptionStatus ? <span className="muted"> ({billing.subscriptionStatus})</span> : null}
              <div className="muted" style={{ fontSize: 12 }}>
                Emails used: {billing.emailsUsed} / {billing.emailQuota}
              </div>
            </div>
            <div className="row">
              <button type="button" className="btn" onClick={() => void handlePlan('basic')}>
                Basic plan
              </button>
              <button type="button" className="btn" onClick={() => void handlePlan('pro')}>
                Pro plan
              </button>
              <button type="button" className="btn" onClick={() => void handlePlan('scale')}>
                Scale plan
              </button>
              <button type="button" className="btn btn-primary" onClick={() => void handlePortal()}>
                Manage subscription
              </button>
            </div>
          </section>
        </>
      ) : (
        <p className="muted">Loading billing…</p>
      )}
    </div>
  );
}
