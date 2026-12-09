import type { AuthMode } from '../auth';
import type { SidecarStatusState } from '../bridge';
import { statusLabel, visibleTabsForMode, type HubTab } from '../state';

export interface SidebarProps {
  mode: AuthMode;
  activeTab: HubTab;
  status: SidecarStatusState;
  computerName: string;
  inboxWaitingCount?: number;
  includePhase2Slots?: boolean;
  onSelectTab: (tab: HubTab) => void;
}

export function Sidebar({
  mode,
  activeTab,
  status,
  computerName,
  inboxWaitingCount = 0,
  includePhase2Slots = false,
  onSelectTab,
}: SidebarProps) {
  const tabs = visibleTabsForMode(mode, { includePhase2: includePhase2Slots });

  return (
    <aside className="sidebar" aria-label="Primary navigation">
      <div className="sidebar-brand">
        <span>Unstuck</span>
        <span className={`badge badge-${status}`} data-testid="status-badge">
          {statusLabel(status)}
        </span>
      </div>
      <div className="muted" style={{ fontSize: 12 }}>
        {computerName} · {mode === 'cloud' ? 'Cloud' : 'Self-hosted'}
      </div>
      <nav className="sidebar-nav">
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`nav-btn${activeTab === tab.id ? ' active' : ''}`}
            aria-current={activeTab === tab.id ? 'page' : undefined}
            onClick={() => onSelectTab(tab.id)}
          >
            {tab.label}
            {tab.id === 'inbox' && inboxWaitingCount > 0 ? (
              <>
                {' '}
                <span className="badge badge-needs_you" data-testid="inbox-badge">
                  ({inboxWaitingCount})
                </span>
              </>
            ) : null}
          </button>
        ))}
      </nav>
    </aside>
  );
}
