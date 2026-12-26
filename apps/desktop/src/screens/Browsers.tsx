import { useEffect, useState, type FormEvent } from 'react';
import type { AppToSidecar, SidecarAgentInfo, SidecarProfileInfo, SidecarProfileSiteInfo } from '../bridge';
import { ProfileCookies } from '../components/ProfileCookies';

export interface BrowsersProps {
  profiles: SidecarProfileInfo[];
  agent: SidecarAgentInfo | null;
  profileSitesById?: Record<string, SidecarProfileSiteInfo[]>;
  onSend: (cmd: AppToSidecar) => Promise<void> | void;
  onOpenBrowser: (profileId?: string) => Promise<void> | void;
  onStopAgent: () => Promise<void> | void;
}

export function Browsers({
  profiles,
  agent,
  profileSitesById = {},
  onSend,
  onOpenBrowser,
  onStopAgent,
}: BrowsersProps) {
  const [newName, setNewName] = useState('');
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState('');
  const [inspectedProfileId, setInspectedProfileId] = useState<string | null>(null);
  const [loadingProfileId, setLoadingProfileId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void Promise.resolve(onSend({ t: 'profile_list' })).catch(() => undefined);
  }, [onSend]);

  useEffect(() => {
    if (loadingProfileId && profileSitesById[loadingProfileId] !== undefined) {
      setLoadingProfileId(null);
    }
  }, [loadingProfileId, profileSitesById]);

  async function handleToggleSites(id: string) {
    if (inspectedProfileId === id) {
      setInspectedProfileId(null);
      return;
    }
    setInspectedProfileId(id);
    setLoadingProfileId(id);
    await onSend({ t: 'profile_sites', id });
  }

  async function handleRefreshSites(id: string) {
    setLoadingProfileId(id);
    await onSend({ t: 'profile_sites', id });
  }

  async function handleClearSite(id: string, domain: string) {
    await onSend({ t: 'profile_clear_site', id, domain });
  }

  async function handleCreate(e: FormEvent) {
    e.preventDefault();
    if (!newName.trim()) return;
    setError(null);
    try {
      await onSend({ t: 'profile_create', name: newName.trim() });
      setNewName('');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleRename(id: string) {
    if (!editingName.trim()) return;
    setError(null);
    try {
      await onSend({ t: 'profile_rename', id, name: editingName.trim() });
      setEditingId(null);
      setEditingName('');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>Browsers &amp; Sessions</h1>

      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}

      {agent ? (
        <section className="card stack">
          <div className="between">
            <div>
              <strong>
                {agent.keyed === true ? (
                  `Active agent: ${agent.keyName}`
                ) : (
                  <>
                    Active agent calls itself “<bdi>{agent.keyName}</bdi>”
                  </>
                )}
              </strong>
              <div className="muted" style={{ fontSize: 12 }}>
                Profile: {agent.profileName}
                {agent.site ? ` · ${agent.site}` : ''}
              </div>
            </div>
            <button type="button" className="btn btn-danger" onClick={() => void onStopAgent()}>
              Stop agent
            </button>
          </div>
          {agent.tabs && agent.tabs.length > 0 ? (
            <ul style={{ margin: 0, paddingLeft: 18 }}>
              {agent.tabs.map((tab) => (
                <li key={tab.id}>
                  <strong>{tab.title || tab.url}</strong> <span className="muted">({tab.url})</span>
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : null}

      <section className="card stack">
        <h2 style={{ margin: 0, fontSize: 15 }}>Isolated Chrome profiles</h2>
        <form className="row" onSubmit={(e) => void handleCreate(e)}>
          <input
            className="input"
            placeholder="New profile name"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={!newName.trim()}>
            Create profile
          </button>
        </form>

        <div className="stack">
          {profiles.map((p) => (
            <div key={p.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--color-muted)' }}>
              <div className="between">
                <div>
                  {editingId === p.id ? (
                    <div className="row">
                      <input
                        className="input"
                        aria-label="Rename profile"
                        value={editingName}
                        onChange={(e) => setEditingName(e.target.value)}
                      />
                      <button type="button" className="btn btn-primary" onClick={() => void handleRename(p.id)}>
                        Save
                      </button>
                    </div>
                  ) : (
                    <>
                      <strong>{p.name}</strong>
                      {p.isDefault ? <span className="muted"> (default)</span> : null}
                      {p.active ? <span className="badge badge-agent" style={{ marginLeft: 8 }}>Active</span> : null}
                    </>
                  )}
                </div>
                <div className="row">
                  <button type="button" className="btn" onClick={() => void onOpenBrowser(p.id)}>
                    Open
                  </button>
                  <button type="button" className="btn" onClick={() => void handleToggleSites(p.id)}>
                    {inspectedProfileId === p.id ? 'Hide sites' : 'Sites'}
                  </button>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => {
                      setEditingId(p.id);
                      setEditingName(p.name);
                    }}
                  >
                    Rename
                  </button>
                  <button type="button" className="btn" onClick={() => void onSend({ t: 'profile_wipe', id: p.id })}>
                    Wipe
                  </button>
                  {!p.isDefault ? (
                    <button type="button" className="btn btn-danger" onClick={() => void onSend({ t: 'profile_delete', id: p.id })}>
                      Delete
                    </button>
                  ) : null}
                </div>
              </div>
              {inspectedProfileId === p.id ? (
                <ProfileCookies
                  profileId={p.id}
                  profileName={p.name}
                  sites={profileSitesById[p.id]}
                  loading={loadingProfileId === p.id}
                  onRefresh={handleRefreshSites}
                  onClearSite={handleClearSite}
                />
              ) : null}
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
