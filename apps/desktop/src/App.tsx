import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  clearStoredSession,
  createPkceSession,
  exchangeCloudAuth,
  loadStoredSession,
  pairSelfHostedRelay,
  type PkceSession,
  type SecretStorage,
  type StoredAuthSession,
} from './auth';
import type {
  ActivityEntry,
  DesktopAppState,
  NeedsYouPrompt,
  PendingApproval,
  SidecarBridge,
  SidecarStatusState,
} from './bridge';
import { createCloudApi, type CloudApi } from './cloud-api';
import { Sidebar } from './components/Sidebar';
import { createInboxPoller, validateViewerUrl, type InboxPoller, type InboxState } from './inbox';
import { Approve } from './screens/Approve';
import { Billing } from './screens/Billing';
import { Browsers } from './screens/Browsers';
import { Devices } from './screens/Devices';
import { FirstRun } from './screens/FirstRun';
import { History } from './screens/History';
import { Inbox } from './screens/Inbox';
import { Keys } from './screens/Keys';
import { NeedsYou } from './screens/NeedsYou';
import { Overview } from './screens/Overview';
import { OwnRelay } from './screens/OwnRelay';
import { Settings } from './screens/Settings';
import { SignIn } from './screens/SignIn';
import {
  createBrowserSettingsStore,
  errorMessage,
  MAX_PERSISTED_LOCAL_ACTIVITY,
  statusLabel,
  visibleTabsForMode,
  type DesktopSettingsStore,
  type HubTab,
  type LocalSettings,
} from './state';

const TAB_TITLES: Record<HubTab, string> = {
  overview: 'Overview',
  browsers: 'Browsers & Sessions',
  inbox: 'Live Inbox',
  devices: 'Devices',
  history: 'History',
  activity: 'Activity',
  keys: 'API Keys',
  billing: 'Billing',
  settings: 'Settings',
};

export type WindowKind = 'main' | 'approve' | 'needs-you';

export interface AuxiliaryWindows {
  openApprove: (approval: PendingApproval) => Promise<void>;
  openNeedsYou: (prompt: NeedsYouPrompt) => Promise<void>;
  closeAuxiliary: (label: 'approve' | 'needs-you') => Promise<void>;
  openViewer?: (url: string) => Promise<void>;
  getInitialPrompt?: (label: 'approve' | 'needs-you') => Promise<PendingApproval | NeedsYouPrompt | null>;
}

export interface AppProps {
  bridge: SidecarBridge;
  secrets: SecretStorage;
  settingsStore?: DesktopSettingsStore;
  fetchFn?: typeof fetch;
  openExternal?: (url: string) => Promise<void>;
  copyText?: (text: string) => Promise<void>;
  sendNotification?: (title: string, body: string) => Promise<void>;
  setAutostart?: (enabled: boolean) => Promise<void>;
  onStatusChange?: (status: SidecarStatusState) => void;
  subscribeDeepLink?: (handler: (url: string) => void) => Promise<() => void> | (() => void);
  cloudApiFactory?: (token: string, onUnauthorized: () => void) => CloudApi;
  windows?: AuxiliaryWindows;
  windowKind?: WindowKind;
  inboxPollIntervalMs?: number;
  profilesDir?: string;
  downloadsDir?: string;
}

const defaultCopyText = async (text: string) => {
  await navigator.clipboard?.writeText(text);
};

const EMPTY_INBOX_STATE: InboxState = {
  items: [],
  waitingCount: 0,
  loading: false,
  error: null,
  rejectedCount: 0,
};

export function App({
  bridge,
  secrets,
  settingsStore: providedStore,
  fetchFn,
  openExternal,
  copyText = defaultCopyText,
  sendNotification,
  setAutostart,
  onStatusChange,
  subscribeDeepLink,
  cloudApiFactory,
  windows,
  windowKind = 'main',
  inboxPollIntervalMs,
  profilesDir = 'profiles',
  downloadsDir = 'downloads',
}: AppProps) {
  const settingsStore = useMemo(() => providedStore ?? createBrowserSettingsStore(), [providedStore]);
  const [settings, setSettings] = useState<LocalSettings>(() => settingsStore.load());
  const [localActivity, setLocalActivity] = useState<ActivityEntry[]>(() => settingsStore.loadActivity());
  const [sidecarState, setSidecarState] = useState<DesktopAppState>(() => bridge.getState());
  const [session, setSession] = useState<StoredAuthSession | null>(null);
  const [authLoaded, setAuthLoaded] = useState(false);
  const [authView, setAuthView] = useState<'signin' | 'own-relay'>('signin');
  const [pendingPkce, setPendingPkce] = useState<PkceSession | null>(null);
  const [authError, setAuthError] = useState<string | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [activeTab, setActiveTab] = useState<HubTab>('overview');
  const [initialApprove, setInitialApprove] = useState<PendingApproval | null>(null);
  const [initialNeedsYou, setInitialNeedsYou] = useState<NeedsYouPrompt | null>(null);
  const [inboxState, setInboxState] = useState<InboxState>(EMPTY_INBOX_STATE);
  const inboxPollerRef = useRef<InboxPoller | null>(null);
  const pendingPkceRef = useRef<PkceSession | null>(null);
  const openApprovalIdRef = useRef<string | null>(null);
  const openNeedsYouKeyRef = useRef<string | null>(null);
  pendingPkceRef.current = pendingPkce;

  const handleAuthRevoked = useCallback(async () => {
    await clearStoredSession(secrets);
    setSession(null);
    setPendingPkce(null);
    setAuthView('signin');
    setAuthError('You were signed out because this desktop session was revoked.');
  }, [secrets]);

  // Subscribe to sidecar bridge
  useEffect(() => {
    const off = bridge.subscribe((next) => {
      setSidecarState(next);
    });
    void bridge.start();
    return () => {
      off();
      bridge.stop();
    };
  }, [bridge]);

  // Load initial prompt for auxiliary windows
  useEffect(() => {
    if (windowKind === 'main' || !windows?.getInitialPrompt) return;
    let cancelled = false;
    void windows.getInitialPrompt(windowKind).then((prompt) => {
      if (cancelled || !prompt) return;
      if (windowKind === 'approve' && 'sessionId' in prompt) {
        setInitialApprove(prompt);
      } else if (windowKind === 'needs-you' && 'site' in prompt) {
        setInitialNeedsYou(prompt);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [windowKind, windows]);

  // Load stored secrets on boot (main window only)
  useEffect(() => {
    if (windowKind !== 'main') return;
    let cancelled = false;
    void loadStoredSession(secrets).then((stored) => {
      if (!cancelled) {
        setSession(stored);
        setAuthLoaded(true);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [secrets, windowKind]);

  // React to sidecar status, activity, always_allowed, and auth_revoked (main window only)
  useEffect(() => {
    if (windowKind !== 'main') return;
    onStatusChange?.(sidecarState.status);
  }, [windowKind, sidecarState.status, onStatusChange]);

  // Open/close always-on-top auxiliary windows when prompts appear or clear (main window only)
  useEffect(() => {
    if (windowKind !== 'main' || !windows) return;
    const approval = sidecarState.pendingApproval;
    if (approval) {
      if (openApprovalIdRef.current !== approval.sessionId) {
        openApprovalIdRef.current = approval.sessionId;
        void windows.openApprove(approval);
      }
    } else if (openApprovalIdRef.current !== null) {
      openApprovalIdRef.current = null;
      void windows.closeAuxiliary('approve');
    }
  }, [windowKind, windows, sidecarState.pendingApproval]);

  useEffect(() => {
    if (windowKind !== 'main' || !windows) return;
    const prompt = sidecarState.needsYou;
    const key = prompt ? `${prompt.kind}:${prompt.site}` : null;
    if (prompt && key) {
      if (openNeedsYouKeyRef.current !== key) {
        openNeedsYouKeyRef.current = key;
        void windows.openNeedsYou(prompt);
      }
    } else if (openNeedsYouKeyRef.current !== null) {
      openNeedsYouKeyRef.current = null;
      void windows.closeAuxiliary('needs-you');
    }
  }, [windowKind, windows, sidecarState.needsYou]);

  useEffect(() => {
    if (sidecarState.lastError?.error === 'auth_revoked' && session) {
      bridge.dismissError();
      void handleAuthRevoked();
    }
  }, [sidecarState.lastError, session, bridge, handleAuthRevoked]);

  useEffect(() => {
    if (sidecarState.activity.length === 0) return;
    setLocalActivity((prev) => {
      const merged = [...prev, ...sidecarState.activity.filter((a) => !prev.some((p) => p.at === a.at && p.text === a.text))].slice(
        -MAX_PERSISTED_LOCAL_ACTIVITY,
      );
      settingsStore.saveActivity(merged);
      return merged;
    });
  }, [sidecarState.activity, settingsStore]);

  useEffect(() => {
    if (sidecarState.alwaysAllowedHints.length === 0) return;
    setSettings((prev) => {
      const missing = sidecarState.alwaysAllowedHints.filter((h) => !prev.allowedKeys.includes(h));
      if (missing.length === 0) return prev;
      const next = { ...prev, allowedKeys: [...prev.allowedKeys, ...missing] };
      settingsStore.save(next);
      return next;
    });
  }, [sidecarState.alwaysAllowedHints, settingsStore]);

  const startSidecar = useCallback(
    async (auth: StoredAuthSession, currentSettings: LocalSettings) => {
      await bridge.start();
      await bridge.send({
        t: 'start',
        relayUrl: auth.relayUrl,
        desktopToken: auth.desktopToken,
        privateKeyJwk: auth.privateKeyJwk,
        profilesDir,
        downloadsDir,
        allowPrivate: currentSettings.allowPrivate,
        askEveryConnect: currentSettings.askEveryConnect,
        allowedKeys: currentSettings.allowedKeys,
      });
    },
    [bridge, profilesDir, downloadsDir],
  );

  // Deep link callback listener for Cloud PKCE sign-in (main window only)
  useEffect(() => {
    if (windowKind !== 'main' || !subscribeDeepLink) return;
    let cleanup: (() => void) | undefined;
    let cancelled = false;
    void Promise.resolve(
      subscribeDeepLink((url) => {
        const pending = pendingPkceRef.current;
        if (!pending) return;
        setAuthBusy(true);
        setAuthError(null);
        void exchangeCloudAuth({
          pending,
          callbackUrl: url,
          computerName: settings.computerName,
          secrets,
          fetchFn,
        })
          .then(async (stored) => {
            setSession(stored);
            setPendingPkce(null);
            await startSidecar(stored, settings);
          })
          .catch((err) => {
            setAuthError(errorMessage(err, 'Sign-in failed'));
          })
          .finally(() => {
            setAuthBusy(false);
          });
      }),
    ).then((off) => {
      if (cancelled) off();
      else cleanup = off;
    });
    return () => {
      cancelled = true;
      cleanup?.();
    };
  }, [windowKind, subscribeDeepLink, secrets, fetchFn, settings, startSidecar]);

  const cloudApi = useMemo(() => {
    if (!session || session.mode !== 'cloud' || !session.userSessionToken) return null;
    if (cloudApiFactory) {
      return cloudApiFactory(session.userSessionToken, () => {
        void handleAuthRevoked();
      });
    }
    return createCloudApi({
      token: session.userSessionToken,
      fetchFn,
      onUnauthorized: () => {
        void handleAuthRevoked();
      },
    });
  }, [session, cloudApiFactory, fetchFn, handleAuthRevoked]);

  // Poll cross-agent live Inbox in Cloud mode only (main window, after first run)
  useEffect(() => {
    if (windowKind !== 'main' || !session || session.mode !== 'cloud' || !settings.firstRunDone) {
      inboxPollerRef.current = null;
      if (!session || session.mode !== 'cloud') {
        setInboxState(EMPTY_INBOX_STATE);
      }
      return;
    }
    const poller = createInboxPoller({
      desktopToken: session.desktopToken,
      privateKeyJwk: session.privateKeyJwk,
      deviceId: session.desktopId,
      pollIntervalMs: inboxPollIntervalMs,
      fetchFn,
      onNewAlert: (item) => {
        const body = item.question ? `${item.site}: ${item.question}` : `${item.site} — ${item.reason}`;
        void sendNotification?.(`${item.agentName} needs you`, body);
      },
      onUnauthorized: () => {
        void handleAuthRevoked();
      },
    });
    inboxPollerRef.current = poller;
    const off = poller.subscribe((next) => {
      setInboxState(next);
    });
    poller.start();
    return () => {
      off();
      poller.stop();
      inboxPollerRef.current = null;
    };
  }, [windowKind, session, settings.firstRunDone, inboxPollIntervalMs, fetchFn, sendNotification, handleAuthRevoked]);

  // Ensure activeTab is valid when switching mode
  useEffect(() => {
    if (!session) return;
    const valid = visibleTabsForMode(session.mode).map((t) => t.id);
    if (!valid.includes(activeTab)) {
      setActiveTab('overview');
    }
  }, [session, activeTab]);

  const updateSettings = useCallback(
    (next: LocalSettings) => {
      setSettings(next);
      settingsStore.save(next);
      void bridge.send({
        t: 'settings',
        allowPrivate: next.allowPrivate,
        askEveryConnect: next.askEveryConnect,
        allowedKeys: next.allowedKeys,
      });
    },
    [bridge, settingsStore],
  );

  // Standalone auxiliary window modes
  if (windowKind === 'approve') {
    const approval = sidecarState.pendingApproval ?? initialApprove;
    return (
      <main style={{ padding: 16 }}>
        {approval ? (
          <Approve
            approval={approval}
            onDecision={(id, d) => {
              setInitialApprove(null);
              void bridge.approve(id, d);
              void windows?.closeAuxiliary('approve');
            }}
          />
        ) : (
          <p className="muted">No pending approval.</p>
        )}
      </main>
    );
  }

  if (windowKind === 'needs-you') {
    const prompt = sidecarState.needsYou ?? initialNeedsYou;
    return (
      <main style={{ padding: 12 }}>
        {prompt ? (
          <NeedsYou
            prompt={prompt}
            onAnswer={(outcome) => {
              setInitialNeedsYou(null);
              void bridge.answerNeedsYou(outcome);
              void windows?.closeAuxiliary('needs-you');
            }}
            onNotify={sendNotification}
          />
        ) : (
          <p className="muted">All clear.</p>
        )}
      </main>
    );
  }

  if (!authLoaded) {
    return (
      <main className="auth-shell">
        <p className="muted">Loading Unstuck…</p>
      </main>
    );
  }

  if (!session) {
    const authContent =
      authView === 'own-relay' ? (
        <OwnRelay
          defaultComputerName={settings.computerName}
          error={authError}
          busy={authBusy}
          onBack={() => {
            setAuthError(null);
            setAuthView('signin');
          }}
          onPair={async ({ relayUrl, code, computerName }) => {
            setAuthBusy(true);
            setAuthError(null);
            try {
              const stored = await pairSelfHostedRelay({ relayUrl, code, computerName, secrets, fetchFn });
              const nextSettings = { ...settings, computerName };
              setSettings(nextSettings);
              settingsStore.save(nextSettings);
              setSession(stored);
              setActiveTab('overview');
              await startSidecar(stored, nextSettings);
            } catch (err) {
              setAuthError(errorMessage(err, 'Relay pairing failed'));
            } finally {
              setAuthBusy(false);
            }
          }}
        />
      ) : (
        <SignIn
          computerName={settings.computerName}
          pendingPkce={pendingPkce}
          error={authError}
          busy={authBusy}
          profileCount={sidecarState.profiles.length}
          onNavigate={setActiveTab}
          onStartCloudSignIn={async () => {
            setAuthBusy(true);
            setAuthError(null);
            try {
              const pkce = await createPkceSession(settings.computerName);
              setPendingPkce(pkce);
              await openExternal?.(pkce.loginUrl);
            } catch (err) {
              setAuthError(errorMessage(err, 'Could not open browser'));
            } finally {
              setAuthBusy(false);
            }
          }}
          onSubmitShortCode={async (shortCode) => {
            setAuthBusy(true);
            setAuthError(null);
            try {
              const pkce = pendingPkce ?? (await createPkceSession(settings.computerName));
              const stored = await exchangeCloudAuth({
                pending: pkce,
                shortCode,
                computerName: settings.computerName,
                secrets,
                fetchFn,
              });
              setSession(stored);
              setPendingPkce(null);
              setActiveTab('overview');
              await startSidecar(stored, settings);
            } catch (err) {
              setAuthError(errorMessage(err, 'Invalid code'));
            } finally {
              setAuthBusy(false);
            }
          }}
          onUseOwnRelay={() => {
            setAuthError(null);
            setAuthView('own-relay');
          }}
        />
      );

    return (
      <div className="hub-layout">
        <Sidebar
          mode="signed-out"
          activeTab={activeTab === 'browsers' || activeTab === 'settings' ? activeTab : 'overview'}
          status={sidecarState.status}
          computerName={settings.computerName}
          profileCount={sidecarState.profiles.length}
          onSelectTab={(tab) => {
            setActiveTab(tab);
          }}
          onConnectAccount={() => {
            setActiveTab('overview');
            setAuthView('signin');
          }}
        />
        <div className="hub-shell">
          <header className="topbar">
            <div className="topbar-title">
              <span>{activeTab === 'browsers' || activeTab === 'settings' ? TAB_TITLES[activeTab] : 'Connect Unstuck Desktop'}</span>
              <span className="topbar-crumb">{settings.computerName}</span>
            </div>
            <div className="topbar-actions">
              <span className="badge badge-offline">
                <span className="status-dot status-dot-offline" aria-hidden="true" />
                Not connected
              </span>
            </div>
          </header>
          <main className="hub-main">
            <div className="hub-content">
              {activeTab === 'browsers' || activeTab === 'settings' ? (
                <div className="connect-banner">
                  <div>
                    <strong>Connect your account</strong>
                    <div className="muted" style={{ fontSize: 12 }}>
                      Sign in with Unstuck Cloud or pair a self-hosted relay to let agents use your browser profiles.
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => {
                      setActiveTab('overview');
                      setAuthView('signin');
                    }}
                  >
                    Sign in
                  </button>
                </div>
              ) : null}

              {activeTab === 'browsers' ? (
                <Browsers
                  profiles={sidecarState.profiles}
                  agent={sidecarState.agent}
                  profileSitesById={sidecarState.profileSitesById}
                  onSend={(cmd) => bridge.send(cmd)}
                  onOpenBrowser={(profileId) => bridge.openAgentBrowser(profileId)}
                  onStopAgent={() => bridge.stopAgent()}
                />
              ) : activeTab === 'settings' ? (
                <Settings
                  mode="self-hosted"
                  relayUrl="Not connected"
                  settings={settings}
                  onUpdateSettings={updateSettings}
                  onRenameComputer={async (name) => {
                    const next = { ...settings, computerName: name };
                    setSettings(next);
                    settingsStore.save(next);
                  }}
                  onToggleAutostart={async (enabled) => {
                    await setAutostart?.(enabled);
                    const next = { ...settings, startAtLogin: enabled };
                    setSettings(next);
                    settingsStore.save(next);
                  }}
                  onSignOut={async () => {
                    setActiveTab('overview');
                  }}
                />
              ) : (
                authContent
              )}
            </div>
          </main>
        </div>
      </div>
    );
  }

  if (!settings.firstRunDone) {
    return (
      <FirstRun
        computerName={settings.computerName}
        onOpenAgentBrowser={() => bridge.openAgentBrowser()}
        onCopy={copyText}
        onContinue={() => {
          const next = { ...settings, firstRunDone: true };
          setSettings(next);
          settingsStore.save(next);
        }}
      />
    );
  }

  return (
    <div className="hub-layout">
      <Sidebar
        mode={session.mode}
        activeTab={activeTab}
        status={sidecarState.status}
        computerName={settings.computerName}
        agent={sidecarState.agent}
        profileCount={sidecarState.profiles.length}
        inboxWaitingCount={session.mode === 'cloud' ? inboxState.waitingCount : 0}
        onSelectTab={setActiveTab}
      />
      <div className="hub-shell">
        <header className="topbar">
          <div className="topbar-title">
            <span>{TAB_TITLES[activeTab]}</span>
            <span className="topbar-crumb">
              {settings.computerName} · {session.mode === 'cloud' ? 'Cloud' : 'Self-hosted'}
            </span>
          </div>
          <div className="topbar-actions">
            {session.mode === 'cloud' && inboxState.waitingCount > 0 ? (
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => setActiveTab('inbox')}
              >
                <span className="status-dot status-dot-needs_you" aria-hidden="true" />
                {inboxState.waitingCount} waiting
              </button>
            ) : null}
            {sidecarState.agent ? (
              <button type="button" className="btn btn-danger btn-sm" onClick={() => void bridge.stopAgent()}>
                Stop {sidecarState.agent.keyName}
              </button>
            ) : null}
            <span className={`badge badge-${sidecarState.status}`}>
              <span className={`status-dot status-dot-${sidecarState.status}`} aria-hidden="true" />
              {statusLabel(sidecarState.status)}
            </span>
          </div>
        </header>
        <main className="hub-main">
          <div className="hub-content">
            {sidecarState.needsYou ? (
              <NeedsYou
                prompt={sidecarState.needsYou}
                onAnswer={(outcome) => bridge.answerNeedsYou(outcome)}
                onNotify={sendNotification}
              />
            ) : null}

            {activeTab === 'overview' ? (
              <Overview
                mode={session.mode}
                status={sidecarState.status}
                agent={sidecarState.agent}
                computerName={settings.computerName}
                cloudApi={cloudApi}
                profileCount={sidecarState.profiles.length}
                inboxWaitingCount={session.mode === 'cloud' ? inboxState.waitingCount : 0}
                localActivity={localActivity}
                onNavigate={setActiveTab}
                onStopAgent={() => bridge.stopAgent()}
                onCopy={copyText}
              />
            ) : null}

        {activeTab === 'browsers' ? (
          <Browsers
            profiles={sidecarState.profiles}
            agent={sidecarState.agent}
            profileSitesById={sidecarState.profileSitesById}
            onSend={(cmd) => bridge.send(cmd)}
            onOpenBrowser={(profileId) => bridge.openAgentBrowser(profileId)}
            onStopAgent={() => bridge.stopAgent()}
          />
        ) : null}

        {activeTab === 'inbox' && session.mode === 'cloud' ? (
          <Inbox
            items={inboxState.items}
            loading={inboxState.loading}
            error={inboxState.error}
            onRefresh={async () => {
              await inboxPollerRef.current?.pollOnce();
            }}
            onOpenViewer={async (url) => {
              const safe = validateViewerUrl(url);
              if (!safe) throw new Error('Untrusted viewer URL origin');
              if (windows?.openViewer) {
                await windows.openViewer(safe);
              } else {
                await openExternal?.(safe);
              }
            }}
            onOpenInBrowser={
              openExternal
                ? async (url) => {
                    const safe = validateViewerUrl(url);
                    if (!safe) throw new Error('Untrusted viewer URL origin');
                    await openExternal(safe);
                  }
                : undefined
            }
          />
        ) : null}

        {activeTab === 'devices' && session.mode === 'cloud' && cloudApi ? (
          <Devices cloudApi={cloudApi} onCopy={copyText} currentDesktopId={session.desktopId} />
        ) : null}

        {activeTab === 'history' || activeTab === 'activity' ? (
          <History mode={session.mode} cloudApi={cloudApi} localActivity={localActivity} />
        ) : null}

        {activeTab === 'keys' && cloudApi ? <Keys cloudApi={cloudApi} onCopy={copyText} /> : null}

        {activeTab === 'billing' && cloudApi ? (
          <Billing
            cloudApi={cloudApi}
            openExternal={openExternal ?? (async () => undefined)}
          />
        ) : null}

        {activeTab === 'settings' ? (
          <Settings
            mode={session.mode}
            relayUrl={session.relayUrl}
            settings={settings}
            onUpdateSettings={updateSettings}
            onRenameComputer={async (name) => {
              if (session.mode === 'cloud' && cloudApi) {
                await cloudApi.renameSelf(name);
              }
              const next = { ...settings, computerName: name };
              setSettings(next);
              settingsStore.save(next);
            }}
            onToggleAutostart={async (enabled) => {
              await setAutostart?.(enabled);
              const next = { ...settings, startAtLogin: enabled };
              setSettings(next);
              settingsStore.save(next);
            }}
            onSignOut={async () => {
              if (session.mode === 'cloud' && cloudApi) {
                await cloudApi.deleteSelf(session.desktopToken).catch(() => undefined);
              }
              await bridge.send({ t: 'quit' }).catch(() => undefined);
              bridge.stop();
              await clearStoredSession(secrets);
              setSession(null);
              setAuthView('signin');
              setAuthError(null);
            }}
          />
        ) : null}
          </div>
        </main>
      </div>

      {sidecarState.pendingApproval ? (
        <div className="modal-backdrop">
          <Approve approval={sidecarState.pendingApproval} onDecision={(id, d) => bridge.approve(id, d)} />
        </div>
      ) : null}
    </div>
  );
}
