import { useEffect, useState } from 'react';
import type { AuthMode } from '../auth';
import type { SidecarAgentInfo, SidecarStatusState } from '../bridge';
import type { CloudApi, CloudTakeoverStats } from '../cloud-api';
import { buildConnectSnippet, statusLabel } from '../state';

export interface OverviewProps {
  mode: AuthMode;
  status: SidecarStatusState;
  agent: SidecarAgentInfo | null;
  computerName: string;
  cloudApi: CloudApi | null;
  onStopAgent: () => Promise<void> | void;
  onCopy: (text: string) => Promise<void> | void;
}

export function Overview({ mode, status, agent, computerName, cloudApi, onStopAgent, onCopy }: OverviewProps) {
  const [stats, setStats] = useState<CloudTakeoverStats | null>(null);
  const [copied, setCopied] = useState(false);
  const snippet = buildConnectSnippet(computerName);

  useEffect(() => {
    if (mode !== 'cloud' || !cloudApi) {
      setStats(null);
      return;
    }
    let cancelled = false;
    void cloudApi
      .getHistoryStats()
      .then((data) => {
        if (!cancelled) setStats(data);
      })
      .catch(() => {
        if (!cancelled) setStats(null);
      });
    return () => {
      cancelled = true;
    };
  }, [mode, cloudApi]);

  async function handleCopy() {
    await onCopy(`${snippet.js}\n\n# CLI\n${snippet.cli}`);
    setCopied(true);
  }

  return (
    <div className="stack">
      <div className="between">
        <h1 style={{ margin: 0 }}>Overview</h1>
        <span className={`badge badge-${status}`}>{statusLabel(status)}</span>
      </div>

      <section className="card stack">
        <div className="between">
          <div>
            <strong>{computerName}</strong>
            <div className="muted" style={{ fontSize: 12 }}>
              {agent
                ? `Agent ${agent.keyName} on ${agent.profileName}${agent.site ? ` · ${agent.site}` : ''}`
                : 'No agent connected'}
            </div>
          </div>
          {agent ? (
            <button type="button" className="btn btn-danger" onClick={() => void onStopAgent()}>
              Stop agent
            </button>
          ) : null}
        </div>
      </section>

      <section className="card stack">
        <div className="between">
          <h2 style={{ margin: 0, fontSize: 15 }}>Quick connect</h2>
          <button type="button" className="btn" onClick={() => void handleCopy()}>
            {copied ? 'Copied' : 'Copy snippet'}
          </button>
        </div>
        <pre className="code-block">{snippet.js}</pre>
        <pre className="code-block">{snippet.cli}</pre>
      </section>

      {mode === 'cloud' && stats ? (
        <section className="card stack">
          <h2 style={{ margin: 0, fontSize: 15 }}>Last {stats.days} days (Cloud)</h2>
          <div className="row" style={{ gap: 24 }}>
            <div>
              <div className="muted" style={{ fontSize: 12 }}>
                Takeovers
              </div>
              <strong style={{ fontSize: 22 }}>{stats.totals.takeovers}</strong>
            </div>
            <div>
              <div className="muted" style={{ fontSize: 12 }}>
                Opened
              </div>
              <strong style={{ fontSize: 22 }}>{stats.totals.opened}</strong>
            </div>
            <div>
              <div className="muted" style={{ fontSize: 12 }}>
                Not opened
              </div>
              <strong style={{ fontSize: 22 }}>{stats.totals.notOpened}</strong>
            </div>
          </div>
        </section>
      ) : null}
    </div>
  );
}
