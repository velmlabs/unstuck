import type { ReactNode } from 'react';
import type { AuthMode } from '../auth';
import type { SidecarAgentInfo, SidecarStatusState } from '../bridge';
import { statusLabel, visibleTabsForMode, type HubTab, type TabDescriptor } from '../state';
import { AgentName } from './AgentName';

export interface SidebarProps {
  mode: AuthMode | 'signed-out';
  activeTab: HubTab;
  status: SidecarStatusState;
  computerName: string;
  agent?: SidecarAgentInfo | null;
  profileCount?: number;
  inboxWaitingCount?: number;
  includePhase2Slots?: boolean;
  onSelectTab: (tab: HubTab) => void;
  onConnectAccount?: () => void;
}

function TabIcon({ id }: { id: HubTab }): ReactNode {
  const common = {
    className: 'nav-icon',
    viewBox: '0 0 24 24',
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 1.8,
    strokeLinecap: 'round' as const,
    strokeLinejoin: 'round' as const,
    'aria-hidden': true,
  };
  switch (id) {
    case 'overview':
      return (
        <svg {...common}>
          <rect x="3" y="3" width="7" height="7" rx="1.5" />
          <rect x="14" y="3" width="7" height="7" rx="1.5" />
          <rect x="3" y="14" width="7" height="7" rx="1.5" />
          <rect x="14" y="14" width="7" height="7" rx="1.5" />
        </svg>
      );
    case 'inbox':
      return (
        <svg {...common}>
          <polyline points="22 12 16 12 14 15 10 15 8 12 2 12" />
          <path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z" />
        </svg>
      );
    case 'browsers':
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="9" />
          <line x1="3.6" y1="9" x2="20.4" y2="9" />
          <line x1="3.6" y1="15" x2="20.4" y2="15" />
          <path d="M11.5 3a17 17 0 0 0 0 18" />
          <path d="M12.5 3a17 17 0 0 1 0 18" />
        </svg>
      );
    case 'computer-use':
      return (
        <svg {...common}>
          <rect x="2" y="4" width="20" height="13" rx="2" />
          <line x1="8" y1="21" x2="16" y2="21" />
          <line x1="12" y1="17" x2="12" y2="21" />
        </svg>
      );
    case 'history':
    case 'activity':
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="9" />
          <polyline points="12 7 12 12 15 15" />
        </svg>
      );
    case 'keys':
      return (
        <svg {...common}>
          <circle cx="7.5" cy="15.5" r="4.5" />
          <path d="m21 2-9.6 9.6" />
          <path d="m15.5 7.5 3 3L22 7l-3-3" />
        </svg>
      );
    case 'devices':
      return (
        <svg {...common}>
          <rect x="5" y="2" width="14" height="20" rx="2" />
          <line x1="12" y1="18" x2="12.01" y2="18" />
        </svg>
      );
    case 'billing':
      return (
        <svg {...common}>
          <rect x="2" y="5" width="20" height="14" rx="2" />
          <line x1="2" y1="10" x2="22" y2="10" />
        </svg>
      );
    case 'settings':
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="3" />
          <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
        </svg>
      );
  }
}

const SIGNED_OUT_TABS: TabDescriptor[] = [
  { id: 'overview', label: 'Overview' },
  { id: 'browsers', label: 'Browsers & Sessions' },
  { id: 'computer-use', label: 'Computer use' },
  { id: 'devices', label: 'Devices' },
  { id: 'settings', label: 'Settings' },
];

const WORKSPACE_IDS = new Set<HubTab>(['overview', 'inbox', 'browsers', 'computer-use']);
const MANAGEMENT_IDS = new Set<HubTab>(['history', 'activity', 'keys', 'devices', 'billing']);
const SYSTEM_IDS = new Set<HubTab>(['settings']);

export function Sidebar({
  mode,
  activeTab,
  status,
  computerName,
  agent = null,
  profileCount = 0,
  inboxWaitingCount = 0,
  includePhase2Slots = false,
  onSelectTab,
  onConnectAccount,
}: SidebarProps) {
  const tabs = mode === 'signed-out' ? SIGNED_OUT_TABS : visibleTabsForMode(mode, { includePhase2: includePhase2Slots });

  const sections: { label: string; items: TabDescriptor[] }[] = [
    { label: 'Workspace', items: tabs.filter((t) => WORKSPACE_IDS.has(t.id)) },
    { label: 'Management', items: tabs.filter((t) => MANAGEMENT_IDS.has(t.id)) },
    { label: 'System', items: tabs.filter((t) => SYSTEM_IDS.has(t.id)) },
  ].filter((s) => s.items.length > 0);

  const modeLabel = mode === 'cloud' ? 'Cloud' : mode === 'self-hosted' ? 'Self-hosted' : 'Not connected';

  return (
    <aside className="sidebar" aria-label="Primary navigation">
      <div className="sidebar-header">
        <div className="sidebar-brand">
          <span className="brand-mark" aria-hidden="true">
            U
          </span>
          <span>Unstuck</span>
        </div>
        <span className="brand-pill">Desktop</span>
      </div>

      <div className="sidebar-scroll">
        {sections.map((section) => (
          <div key={section.label} className="sidebar-section">
            <div className="sidebar-section-label">{section.label}</div>
            <nav className="sidebar-nav" aria-label={section.label}>
              {section.items.map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  className={`nav-btn${activeTab === tab.id ? ' active' : ''}`}
                  aria-current={activeTab === tab.id ? 'page' : undefined}
                  onClick={() => onSelectTab(tab.id)}
                >
                  <span className="nav-btn-left">
                    <TabIcon id={tab.id} />
                    <span>{tab.label}</span>
                  </span>
                  {tab.id === 'inbox' && inboxWaitingCount > 0 ? (
                    <span className="badge badge-needs_you" data-testid="inbox-badge">
                      ({inboxWaitingCount})
                    </span>
                  ) : null}
                  {tab.id === 'browsers' && profileCount > 0 ? (
                    <span className="nav-count" aria-hidden="true">
                      {profileCount}
                    </span>
                  ) : null}
                </button>
              ))}
            </nav>
          </div>
        ))}
      </div>

      <div className="sidebar-footer">
        <div className="sidebar-status-card">
          <div className="between">
            <span className="row" style={{ gap: 7, fontSize: 12.5, fontWeight: 600 }}>
              <span className={`status-dot status-dot-${status}`} aria-hidden="true" />
              <span>{computerName}</span>
            </span>
            <span className={`badge badge-${status}`} data-testid="status-badge">
              {statusLabel(status)}
            </span>
          </div>
          <div className="muted" style={{ fontSize: 11.5 }}>
            {agent ? (
              <>
                <AgentName agent={agent} /> · {agent.profileName}
              </>
            ) : (
              modeLabel
            )}
          </div>
        </div>
        {mode === 'signed-out' && activeTab !== 'overview' && onConnectAccount ? (
          <button type="button" className="btn btn-primary btn-sm" onClick={onConnectAccount}>
            Connect account
          </button>
        ) : null}
      </div>
    </aside>
  );
}
