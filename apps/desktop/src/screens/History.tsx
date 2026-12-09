import { useCallback, useEffect, useState } from 'react';
import type { AuthMode } from '../auth';
import type { ActivityEntry } from '../bridge';
import type { CloudApi, CloudHistoryItem } from '../cloud-api';

export interface HistoryProps {
  mode: AuthMode;
  cloudApi: CloudApi | null;
  localActivity: ActivityEntry[];
}

export function History({ mode, cloudApi, localActivity }: HistoryProps) {
  const [items, setItems] = useState<CloudHistoryItem[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [keyFilter, setKeyFilter] = useState('');
  const [stateFilter, setStateFilter] = useState('');
  const [loading, setLoading] = useState(false);

  const loadPage = useCallback(
    async (before?: string | null) => {
      if (mode !== 'cloud' || !cloudApi) return;
      setLoading(true);
      try {
        const page = await cloudApi.getHistory({
          before: before ?? undefined,
          key: keyFilter.trim() || undefined,
          state: stateFilter || undefined,
        });
        setItems((prev) => (before ? [...prev, ...page.takeovers] : page.takeovers));
        setNextCursor(page.next);
      } catch {
        // 401 handled by CloudApi onUnauthorized callback
      } finally {
        setLoading(false);
      }
    },
    [mode, cloudApi, keyFilter, stateFilter],
  );

  useEffect(() => {
    void loadPage(null);
  }, [loadPage]);

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>{mode === 'cloud' ? 'History' : 'Activity'}</h1>

      {mode === 'cloud' ? (
        <section className="card stack">
          <div className="between">
            <h2 style={{ margin: 0, fontSize: 15 }}>Cloud takeover history (30 days)</h2>
            <div className="row">
              <input
                className="input"
                aria-label="Filter by key"
                placeholder="Key ID"
                value={keyFilter}
                onChange={(e) => setKeyFilter(e.target.value)}
              />
              <select
                className="select"
                aria-label="Filter by status"
                value={stateFilter}
                onChange={(e) => setStateFilter(e.target.value)}
              >
                <option value="">All statuses</option>
                <option value="running">Running</option>
                <option value="opened">Opened</option>
                <option value="not_opened">Not opened</option>
              </select>
            </div>
          </div>

          {items.length === 0 ? (
            <p className="muted" style={{ margin: 0 }}>
              {loading ? 'Loading…' : 'No Cloud takeovers yet.'}
            </p>
          ) : (
            <table className="table">
              <thead>
                <tr>
                  <th>Session</th>
                  <th>Key</th>
                  <th>Status</th>
                  <th>Charge</th>
                </tr>
              </thead>
              <tbody>
                {items.map((row) => (
                  <tr key={row.sessionId}>
                    <td>{row.sessionId}</td>
                    <td>{row.keyName ?? row.keyId}</td>
                    <td>{row.state}</td>
                    <td>{row.charge ?? '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          {nextCursor ? (
            <div>
              <button type="button" className="btn" disabled={loading} onClick={() => void loadPage(nextCursor)}>
                Load more
              </button>
            </div>
          ) : null}
        </section>
      ) : null}

      <section className="card stack">
        <h2 style={{ margin: 0, fontSize: 15 }}>Local browser activity (last 50)</h2>
        {localActivity.length === 0 ? (
          <p className="muted" style={{ margin: 0 }}>
            No local session activity yet.
          </p>
        ) : (
          <ul style={{ margin: 0, paddingLeft: 18 }}>
            {localActivity.map((entry, idx) => (
              <li key={`${entry.at}-${idx}`}>
                <span className="muted">{new Date(entry.at).toLocaleTimeString()}</span> — {entry.text}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
