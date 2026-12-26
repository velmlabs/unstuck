import { useEffect, useState } from 'react';
import type { AuthMode } from '../auth';
import type { ActivityEntry, SidecarAgentInfo, SidecarStatusState } from '../bridge';
import type { CloudApi, CloudTakeoverStats } from '../cloud-api';
import { AgentName } from '../components/AgentName';
import { KeyBadge } from '../components/KeyBadge';
import { buildConnectSnippet, statusLabel, type HubTab } from '../state';

export interface OverviewProps {
  mode: AuthMode;
  status: SidecarStatusState;
  agent: SidecarAgentInfo | null;
  computerName: string;
  cloudApi: CloudApi | null;
  profileCount?: number;
  inboxWaitingCount?: number;
  localActivity?: ActivityEntry[];
  onNavigate?: (tab: HubTab) => void;
  onOpenGuide?: () => void;
  onStopAgent: () => Promise<void> | void;
  onCopy: (text: string) => Promise<void> | void;
}

export function Overview({
  mode,
  status,
  agent,
  computerName,
  cloudApi,
  profileCount = 0,
  inboxWaitingCount = 0,
  localActivity = [],
  onNavigate,
  onOpenGuide,
  onStopAgent,
  onCopy,
}: OverviewProps) {
  const [stats, setStats] = useState<CloudTakeoverStats | null>(null);
  const [copied, setCopied] = useState(false);
  const [snippetTab, setSnippetTab] = useState<'js' | 'cli'>('js');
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

  const recentLocal = [...localActivity].slice(-6).reverse();

  return (
    <div className="stack">
      <div className="between">
        <div>
          <h1 style={{ margin: 0, fontSize: 20, letterSpacing: '-0.02em' }}>Overview</h1>
          <div className="muted" style={{ fontSize: 12.5 }}>
            {computerName} · {mode === 'cloud' ? 'Unstuck Cloud' : 'Self-hosted relay'}
          </div>
        </div>
        <div className="row">
          {onOpenGuide ? (
            <button type="button" className="btn btn-ghost btn-sm" onClick={onOpenGuide}>
              Setup guide
            </button>
          ) : null}
          <span className={`badge badge-${status}`}>
            <span className={`status-dot status-dot-${status}`} aria-hidden="true" />
            {statusLabel(status)}
          </span>
        </div>
      </div>

      {/* KPI Metric Strip */}
      <div className="kpi-grid">
        <div className="kpi-card">
          <span className="kpi-label">Host status</span>
          <div className="kpi-value" style={{ fontSize: 18 }}>
            {statusLabel(status)}
          </div>
          <span className="kpi-sub">{agent ? `${agent.keyed === true ? agent.keyName : 'Agent'} active` : 'Waiting for agent'}</span>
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
          <span className="kpi-sub">Isolated Chrome profiles</span>
        </div>

        {mode === 'cloud' ? (
          <div className="kpi-card">
            <div className="between">
              <span className="kpi-label">Live inbox</span>
              {onNavigate ? (
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => onNavigate('inbox')}>
                  Open
                </button>
              ) : null}
            </div>
            <div className="kpi-value" style={{ color: inboxWaitingCount > 0 ? 'var(--color-warn)' : undefined }}>
              {inboxWaitingCount}
            </div>
            <span className="kpi-sub">{inboxWaitingCount > 0 ? 'Waiting for you' : 'All caught up'}</span>
          </div>
        ) : null}

        {mode === 'cloud' && stats ? (
          <div className="kpi-card">
            <div className="between">
              <span className="kpi-label">Last {stats.days} days</span>
              {onNavigate ? (
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => onNavigate('history')}>
                  History
                </button>
              ) : null}
            </div>
            <div className="kpi-value">{stats.totals.takeovers}</div>
            <span className="kpi-sub tabular">
              {stats.totals.opened} opened · {stats.totals.notOpened} not opened
            </span>
          </div>
        ) : null}
      </div>

      {/* Main 2-column command-center grid */}
      <div className="overview-grid">
        <div className="stack">
          <section className="card stack">
            <div className="card-header" style={{ marginBottom: 0 }}>
              <div>
                <h2 className="card-title">Live session monitor</h2>
                <p className="card-subtitle">Real-time agent connection on {computerName}</p>
              </div>
              {agent ? (
                <button type="button" className="btn btn-danger btn-sm" onClick={() => void onStopAgent()}>
                  Stop agent
                </button>
              ) : null}
            </div>

            {agent ? (
              <div className="stack" style={{ gap: 8 }}>
                <div className="between">
                  <div>
                    <strong><AgentName agent={agent} /></strong>
                    <div className="muted" style={{ fontSize: 12 }}>
                      Profile: <strong>{agent.profileName}</strong>
                      {agent.site ? ` · ${agent.site}` : ''}
                    </div>
                  </div>
                  <span className="row">
                    <KeyBadge keyed={agent.keyed} />
                    <span className="badge badge-agent">Connected</span>
                  </span>
                </div>
                {agent.tabs && agent.tabs.length > 0 ? (
                  <div className="muted" style={{ fontSize: 12 }}>
                    {agent.tabs.length} open tab{agent.tabs.length === 1 ? '' : 's'}
                  </div>
                ) : null}
              </div>
            ) : (
              <div className="muted" style={{ fontSize: 13 }}>
                No agent connected. Start an agent with the snippet on the right to see live tabs, site activity, and approval prompts here.
              </div>
            )}
          </section>

          <section className="card stack">
            <div className="card-header" style={{ marginBottom: 0 }}>
              <div>
                <h2 className="card-title">Recent local activity</h2>
                <p className="card-subtitle">Latest browser &amp; agent events on this machine</p>
              </div>
              {onNavigate ? (
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => onNavigate(mode === 'cloud' ? 'history' : 'activity')}
                >
                  View all
                </button>
              ) : null}
            </div>
            {recentLocal.length === 0 ? (
              <div className="muted" style={{ fontSize: 13 }}>
                No local activity recorded yet.
              </div>
            ) : (
              <ul className="timeline">
                {recentLocal.map((entry, idx) => (
                  <li key={`${entry.at}-${idx}`} className="timeline-item">
                    <span>{entry.text}</span>
                    <span className="timeline-time">{new Date(entry.at).toLocaleTimeString()}</span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>

        <section className="card stack">
          <div className="card-header" style={{ marginBottom: 0 }}>
            <div>
              <h2 className="card-title">Quick connect</h2>
              <p className="card-subtitle">Point any agent at {computerName}</p>
            </div>
            <button type="button" className="btn btn-sm" onClick={() => void handleCopy()}>
              {copied ? 'Copied' : 'Copy snippet'}
            </button>
          </div>
          <div className="seg-tabs" role="tablist" aria-label="Connect snippet format">
            <button
              type="button"
              role="tab"
              aria-selected={snippetTab === 'js'}
              className={`seg-tab${snippetTab === 'js' ? ' active' : ''}`}
              onClick={() => setSnippetTab('js')}
            >
              TypeScript / JS
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={snippetTab === 'cli'}
              className={`seg-tab${snippetTab === 'cli' ? ' active' : ''}`}
              onClick={() => setSnippetTab('cli')}
            >
              CLI
            </button>
          </div>
          <pre className="code-block">{snippetTab === 'js' ? snippet.js : snippet.cli}</pre>
        </section>
      </div>
    </div>
  );
}
