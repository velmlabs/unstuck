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
import type { ActivityEntry, DesktopAppState, SidecarBridge, SidecarStatusState } from './bridge';
import { createCloudApi, type CloudApi } from './cloud-api';
import { Sidebar } from './components/Sidebar';
import { Approve } from './screens/Approve';
import { Billing } from './screens/Billing';
import { Browsers } from './screens/Browsers';
import { FirstRun } from './screens/FirstRun';
import { History } from './screens/History';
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
  visibleTabsForMode,
  type DesktopSettingsStore,
  type HubTab,
  type LocalSettings,
} from './state';

export type WindowKind = 'main' | 'approve' | 'needs-you';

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
  windowKind?: WindowKind;
  profilesDir?: string;
  downloadsDir?: string;
}

const defaultCopyText = async (text: string) => {
  await navigator.clipboard?.writeText(text);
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
  windowKind = 'main',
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
  const pendingPkceRef = useRef<PkceSession | null>(null);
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

  // Load stored secrets on boot
  useEffect(() => {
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
  }, [secrets]);

  // React to sidecar status, activity, always_allowed, and auth_revoked
  useEffect(() => {
    onStatusChange?.(sidecarState.status);
  }, [sidecarState.status, onStatusChange]);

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

  // Deep link callback listener for Cloud PKCE sign-in
  useEffect(() => {
    if (!subscribeDeepLink) return;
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
  }, [subscribeDeepLink, secrets, fetchFn, settings, startSidecar]);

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
    return (
      <main style={{ padding: 16 }}>
        {sidecarState.pendingApproval ? (
          <Approve approval={sidecarState.pendingApproval} onDecision={(id, d) => bridge.approve(id, d)} />
        ) : (
          <p className="muted">No pending approval.</p>
        )}
      </main>
    );
  }

  if (windowKind === 'needs-you') {
    return (
      <main style={{ padding: 12 }}>
        {sidecarState.needsYou ? (
          <NeedsYou
            prompt={sidecarState.needsYou}
            onAnswer={(outcome) => bridge.answerNeedsYou(outcome)}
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
    if (authView === 'own-relay') {
      return (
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
              await startSidecar(stored, nextSettings);
            } catch (err) {
              setAuthError(errorMessage(err, 'Relay pairing failed'));
            } finally {
              setAuthBusy(false);
            }
          }}
        />
      );
    }

    return (
      <SignIn
        computerName={settings.computerName}
        pendingPkce={pendingPkce}
        error={authError}
        busy={authBusy}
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
        onSelectTab={setActiveTab}
      />
      <main className="hub-main">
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
            onStopAgent={() => bridge.stopAgent()}
            onCopy={copyText}
          />
        ) : null}

        {activeTab === 'browsers' ? (
          <Browsers
            profiles={sidecarState.profiles}
            agent={sidecarState.agent}
            onSend={(cmd) => bridge.send(cmd)}
            onOpenBrowser={(profileId) => bridge.openAgentBrowser(profileId)}
            onStopAgent={() => bridge.stopAgent()}
          />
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
              await clearStoredSession(secrets);
              setSession(null);
              setAuthView('signin');
              setAuthError(null);
            }}
          />
        ) : null}
      </main>

      {sidecarState.pendingApproval ? (
        <div className="modal-backdrop">
          <Approve approval={sidecarState.pendingApproval} onDecision={(id, d) => bridge.approve(id, d)} />
        </div>
      ) : null}
    </div>
  );
}
