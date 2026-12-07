import type { SidecarProfileSiteInfo } from '../bridge';

export interface ProfileCookiesProps {
  profileId: string;
  profileName: string;
  sites: SidecarProfileSiteInfo[] | undefined;
  loading?: boolean;
  onRefresh: (profileId: string) => Promise<void> | void;
  onClearSite: (profileId: string, domain: string) => Promise<void> | void;
}

export function ProfileCookies({
  profileId,
  profileName,
  sites,
  loading = false,
  onRefresh,
  onClearSite,
}: ProfileCookiesProps) {
  return (
    <div
      className="stack"
      style={{
        padding: '10px 12px',
        marginTop: 8,
        borderRadius: 6,
        background: 'var(--color-surface-subtle, rgba(127,127,127,0.08))',
      }}
    >
      <div className="between">
        <div>
          <strong style={{ fontSize: 13 }}>Signed-in sites &amp; cookies</strong>
          <span className="muted" style={{ fontSize: 12, marginLeft: 6 }}>
            {profileName}
          </span>
        </div>
        <button type="button" className="btn" onClick={() => void onRefresh(profileId)}>
          Refresh
        </button>
      </div>

      {loading && sites === undefined ? (
        <div className="muted" style={{ fontSize: 12 }}>
          Loading sites…
        </div>
      ) : !sites || sites.length === 0 ? (
        <div className="muted" style={{ fontSize: 12 }}>
          No stored site sessions or cookies.
        </div>
      ) : (
        <div className="stack">
          {sites.map((site) => (
            <div key={site.domain} className="between" style={{ padding: '4px 0' }}>
              <div>
                <span>{site.domain}</span>
                <span className="muted" style={{ fontSize: 12, marginLeft: 8 }}>
                  {site.cookieCount} {site.cookieCount === 1 ? 'cookie' : 'cookies'}
                </span>
              </div>
              <button
                type="button"
                className="btn btn-danger"
                aria-label={`Clear ${site.domain}`}
                onClick={() => void onClearSite(profileId, site.domain)}
              >
                Clear
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
