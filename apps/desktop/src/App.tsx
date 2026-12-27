import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { createPkceSession, exchangeCloudAuth, type NativeAuth, type PkceSession, type StoredAuthSession } from './auth';
import type {
  ActivityEntry,
  DesktopAppState,
  NeedsYouPrompt,
  PendingApproval,
  SidecarBridge,
  SidecarStatusState,
} from './bridge';
import { createCloudApi, type CloudApi, type CloudTransport } from './cloud-api';
import { HERE, type CuHub, type CuOpenQuestion } from './computer-use';
import { EngineError } from './components/EngineError';
import { AgentName } from './components/AgentName';
import { ConsentNotice } from './components/ConsentNotice';
import { KeyBadge } from './components/KeyBadge';
import { Sidebar } from './components/Sidebar';
import { UpdateBanner } from './components/UpdateBanner';
import { cancelTakeover } from './cancel';
import type { ControlDevicesApi } from './control-devices';
import { windowOfQuestion, type CuWindowLabel, type CuWindows } from './cu-question';
import type { CuDevicesApi } from './cu-devices';
import type { CuSettingsApi } from './cu-settings';
import { createInboxPoller, validateViewerUrl, type InboxFetch, type InboxPoller, type InboxState } from './inbox';
import { isMac } from './platform';
import { Approve } from './screens/Approve';
import { Billing } from './screens/Billing';
import { Browsers } from './screens/Browsers';
import { CuApprove } from './screens/CuApprove';
import { CuNeedsYou } from './screens/CuNeedsYou';
import { Devices } from './screens/Devices';
import { LiveDevices } from './screens/LiveDevices';
import { SetupGuide } from './screens/SetupGuide';
import { History } from './screens/History';
import { Inbox } from './screens/Inbox';
import { Keys } from './screens/Keys';
import { NeedsYou, needsYouAsk } from './screens/NeedsYou';
import { Overview } from './screens/Overview';
import { OwnRelay } from './screens/OwnRelay';
import { Settings } from './screens/Settings';
import { SignIn } from './screens/SignIn';
import {
  allowedKeyPairs,
  createBrowserSettingsStore,
  DEFAULT_LOCAL_SETTINGS,
  deviceIdOf,
  errorMessage,
  MAX_PERSISTED_LOCAL_ACTIVITY,
  statusLabel,
  visibleTabsForMode,
  type DesktopSettingsStore,
  type HubTab,
  type LocalSettings,
} from './state';
import type { UpdateStatus, Updates } from './updates';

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

/** The tabs that work without an account. */
const SIGNED_OUT_TABS: readonly HubTab[] = ['browsers', 'devices', 'settings'];

export type WindowKind = 'main' | 'approve' | 'needs-you' | 'cu-approve' | 'cu-needs-you';

export interface AuxiliaryWindows {
  openApprove: () => Promise<void>;
  openNeedsYou: () => Promise<void>;
  closeAuxiliary: (label: 'approve' | 'needs-you') => Promise<void>;
  openViewer?: (url: string) => Promise<void>;
  getInitialPrompt?: (label: 'approve' | 'needs-you') => Promise<PendingApproval | NeedsYouPrompt | null>;
}

export interface AppProps {
  bridge: SidecarBridge;
  /** Sign-in, pairing and sign-out, done in Rust. */
  auth: NativeAuth;
  settingsStore?: DesktopSettingsStore;
  /** Cloud requests through Rust (`cloud_request`). */
  cloudTransport?: CloudTransport;
  /** Inbox fetch + unseal through Rust (`inbox_poll`). */
  fetchInbox?: InboxFetch;
  /** Cancels a waiting request by its link. */
  cancelRequest?: (link: string) => Promise<void>;
  openExternal?: (url: string) => Promise<void>;
  copyText?: (text: string) => Promise<void>;
  sendNotification?: (title: string, body: string) => Promise<void>;
  setAutostart?: (enabled: boolean) => Promise<void>;
  onStatusChange?: (status: SidecarStatusState) => void;
  subscribeDeepLink?: (handler: (url: string) => void) => Promise<() => void> | (() => void);
  cloudApiFactory?: (onUnauthorized: () => void) => CloudApi;
  windows?: AuxiliaryWindows;
  windowKind?: WindowKind;
  inboxPollIntervalMs?: number;
  /** This computer's name from the OS (Rust `system_computer_name`); replaces the default "My Computer". */
  getComputerName?: () => Promise<string | null>;
  updates?: Updates;
  /** Computer use. Already started, and it runs for as long as the window does. */
  computerUse?: CuHub;
  cuWindows?: CuWindows;
  cuSettings?: CuSettingsApi;
  cuDevices?: CuDevicesApi;
  /** The devices that may control this computer. */
  controlDevices?: ControlDevicesApi;
}

const NO_CU_QUESTIONS: readonly CuOpenQuestion[] = [];
const noCuQuestions = () => NO_CU_QUESTIONS;
const noCuUpdates = () => () => undefined;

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

const signInUnreadable = () =>
  isMac()
    ? "Unstuck couldn't read your saved sign-in on this Mac. Sign in again."
    : "Unstuck couldn't read your saved sign-in from this computer's keychain. Reopen Unstuck and choose Always Allow, or sign in again.";

export function App({
  bridge,
  auth,
  settingsStore: providedStore,
  cloudTransport,
  fetchInbox,
  cancelRequest = cancelTakeover,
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
  getComputerName,
  updates,
  computerUse,
  cuWindows,
  cuSettings,
  cuDevices,
  controlDevices,
}: AppProps) {
  const settingsStore = useMemo(() => providedStore ?? createBrowserSettingsStore(), [providedStore]);
  const [settings, setSettings] = useState<LocalSettings>(() => settingsStore.load());
  const [localActivity, setLocalActivity] = useState<ActivityEntry[]>(() => settingsStore.loadActivity());
  const [sidecarState, setSidecarState] = useState<DesktopAppState>(() => bridge.getState());
  const [session, setSession] = useState<StoredAuthSession | null>(null);
  const [authLoaded, setAuthLoaded] = useState(false);
  const [authSlow, setAuthSlow] = useState(false);
  const [showGuide, setShowGuide] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus | null>(null);
  const [authView, setAuthView] = useState<'signin' | 'own-relay'>('signin');
  const [pendingPkce, setPendingPkce] = useState<PkceSession | null>(null);
  const [authError, setAuthError] = useState<string | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [activeTab, setActiveTab] = useState<HubTab>('overview');
  const [initialApprove, setInitialApprove] = useState<PendingApproval | null>(null);
  const [initialNeedsYou, setInitialNeedsYou] = useState<NeedsYouPrompt | null>(null);
  const [inboxState, setInboxState] = useState<InboxState>(EMPTY_INBOX_STATE);
  const [cuDrafts] = useState(() => new Map<string, string>());
  const cuQuestions = useSyncExternalStore(computerUse?.subscribe ?? noCuUpdates, computerUse?.questions ?? noCuQuestions);
  const inboxPollerRef = useRef<InboxPoller | null>(null);
  const pendingPkceRef = useRef<PkceSession | null>(null);
  const openApprovalIdRef = useRef<string | null>(null);
  const openNeedsYouKeyRef = useRef<string | null>(null);
  pendingPkceRef.current = pendingPkce;

  const handleAuthRevoked = useCallback(async () => {
    await auth.signOut(false).catch(() => undefined);
    setSession(null);
    setPendingPkce(null);
    setAuthView('signin');
    setAuthError('You were signed out because this desktop session was revoked.');
  }, [auth]);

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

  // Updates (main window only). Listen first, so nothing between the two is missed.
  useEffect(() => {
    if (windowKind !== 'main' || !updates) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      off = await updates.subscribe((next) => {
        if (!cancelled) setUpdateStatus(next);
      });
      if (cancelled) return off();
      const now = await updates.status();
      if (!cancelled) setUpdateStatus(now);
    })().catch(() => undefined);
    return () => {
      cancelled = true;
      off?.();
    };
  }, [windowKind, updates]);

  // Unstuck often runs with only its tray icon, where nobody sees the banner.
  const readyVersion = updateStatus?.state === 'ready' ? updateStatus.version : null;
  const notifiedVersionRef = useRef<string | null>(null);
  useEffect(() => {
    if (!readyVersion || notifiedVersionRef.current === readyVersion) return;
    notifiedVersionRef.current = readyVersion;
    void sendNotification?.(`Unstuck ${readyVersion} is ready`, 'It installs when you quit, or open Unstuck to restart now.');
  }, [readyVersion, sendNotification]);

  // Load initial prompt for auxiliary windows
  useEffect(() => {
    if ((windowKind !== 'approve' && windowKind !== 'needs-you') || !windows?.getInitialPrompt) return;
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

  // A request heard of later means that the one this window opened with is over.
  useEffect(() => {
    if (sidecarState.pendingApproval) setInitialApprove(null);
  }, [sidecarState.pendingApproval]);

  // Load the stored session on boot (main window only). Rust has already started the
  // engine with it and the saved settings.
  useEffect(() => {
    if (windowKind !== 'main') return;
    let cancelled = false;
    // Still waiting after a moment: the system is probably asking the person for access to the keychain.
    const slow = setTimeout(() => setAuthSlow(true), 1000);
    void auth
      .status()
      .catch(() => {
        if (!cancelled) setAuthError(signInUnreadable());
        return null;
      })
      .then((stored) => {
        clearTimeout(slow);
        if (!cancelled) {
          setSession(stored);
          setAuthLoaded(true);
        }
      });
    return () => {
      cancelled = true;
      clearTimeout(slow);
    };
  }, [auth, windowKind]);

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
        void windows.openApprove();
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
        void windows.openNeedsYou();
      }
    } else if (openNeedsYouKeyRef.current !== null) {
      openNeedsYouKeyRef.current = null;
      void windows.closeAuxiliary('needs-you');
    }
  }, [windowKind, windows, sidecarState.needsYou]);

  // The windows of computer use open here and close themselves: only they know whether another question came.
  const seenCuQuestionsRef = useRef(NO_CU_QUESTIONS);
  useEffect(() => {
    if (windowKind !== 'main' || !cuWindows) return;
    const before = seenCuQuestionsRef.current;
    seenCuQuestionsRef.current = cuQuestions;
    const changed = [
      ...cuQuestions.filter((q) => !before.includes(q)),
      // A window shows one question at a time. When that is over, the next one gets the window, which may be closed.
      ...before.filter((q) => !cuQuestions.includes(q)),
    ].map((q) => windowOfQuestion(q.question));
    const waiting = cuQuestions.map((q) => windowOfQuestion(q.question));
    for (const label of new Set<CuWindowLabel>(changed)) {
      if (waiting.includes(label)) void cuWindows.open(label);
    }
  }, [windowKind, cuWindows, cuQuestions]);

  /** The device whose page is to open, until it did. */
  const [deviceToShow, setDeviceToShow] = useState<string | null>(null);
  const deviceShown = useCallback(() => setDeviceToShow(null), []);

  // The window with the question is closed by then, and nobody may be looking at this one.
  useEffect(() => {
    if (windowKind !== 'main' || !computerUse) return;
    return computerUse.onEvent(({ event }) => {
      if (event.t !== 'permits_error' || event.about !== 'keep') return;
      void sendNotification?.('Allowed only once', 'It could not be kept for later. You will be asked again.');
    });
  }, [windowKind, computerUse, sendNotification]);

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

  // Rust saves the granted pair for the engine; keep the names for the Settings list.
  const removedDevicesRef = useRef(new Set<string | null>());
  useEffect(() => {
    if (sidecarState.alwaysAllowed.length === 0) return;
    setSettings((prev) => {
      const missing = sidecarState.alwaysAllowed.filter(
        (a) =>
          !removedDevicesRef.current.has(deviceIdOf(a)) &&
          !prev.allowedKeys.some((k) => k.keyId === a.keyId && k.profileId === a.profileId),
      );
      if (missing.length === 0) return prev;
      const next = { ...prev, allowedKeys: [...prev.allowedKeys, ...missing] };
      settingsStore.save(next);
      return next;
    });
  }, [sidecarState.alwaysAllowed, settingsStore]);

  // Rust and the engine have dropped the pairs of a removed device already.
  const forgetDevice = useCallback(
    (id: string) => {
      removedDevicesRef.current.add(id);
      setSettings((prev) => {
        const next = { ...prev, allowedKeys: prev.allowedKeys.filter((k) => deviceIdOf(k) !== id) };
        settingsStore.save(next);
        return next;
      });
    },
    [settingsStore],
  );

  const signedIn = useCallback((stored: StoredAuthSession) => {
    setSession(stored);
    setPendingPkce(null);
    setActiveTab('overview');
  }, []);

  const startCloudSignIn = useCallback(async () => {
    const pkce = await createPkceSession(settings.computerName);
    setPendingPkce(pkce);
    await openExternal?.(pkce.loginUrl);
  }, [settings.computerName, openExternal]);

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
          native: auth,
        })
          .then(signedIn)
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
  }, [windowKind, subscribeDeepLink, auth, settings.computerName, signedIn]);

  const cloudApi = useMemo(() => {
    if (!session || session.mode !== 'cloud') return null;
    const onUnauthorized = () => {
      void handleAuthRevoked();
    };
    if (cloudApiFactory) return cloudApiFactory(onUnauthorized);
    if (!cloudTransport) return null;
    return createCloudApi({ transport: cloudTransport, onUnauthorized });
  }, [session, cloudApiFactory, cloudTransport, handleAuthRevoked]);

  // Name this desktop after the computer instead of "My Computer". Agents pick a desktop by this exact name
  // (remoteBrowser({ desktop })), so a desktop already signed in to Cloud is renamed there too.
  const nameAdoptedRef = useRef(false);
  useEffect(() => {
    if (windowKind !== 'main' || !getComputerName || !authLoaded || nameAdoptedRef.current) return;
    if (settings.computerName !== DEFAULT_LOCAL_SETTINGS.computerName) return;
    nameAdoptedRef.current = true;
    void (async () => {
      const name = (await getComputerName().catch(() => null))?.trim();
      if (!name || name === DEFAULT_LOCAL_SETTINGS.computerName) return;
      const next = { ...settings, computerName: name };
      setSettings(next);
      settingsStore.save(next);
      if (cloudApi) await cloudApi.renameSelf(name).catch(() => undefined);
    })();
  }, [windowKind, getComputerName, authLoaded, settings, settingsStore, cloudApi]);

  // Poll cross-agent live Inbox in Cloud mode only (main window, after first run)
  useEffect(() => {
    if (windowKind !== 'main' || !session || session.mode !== 'cloud' || !settings.firstRunDone || !fetchInbox) {
      inboxPollerRef.current = null;
      if (!session || session.mode !== 'cloud') {
        setInboxState(EMPTY_INBOX_STATE);
      }
      return;
    }
    const poller = createInboxPoller({
      fetchInbox,
      pollIntervalMs: inboxPollIntervalMs,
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
  }, [windowKind, session, settings.firstRunDone, inboxPollIntervalMs, fetchInbox, sendNotification, handleAuthRevoked]);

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
      // Rust saves these for the next engine start even when the engine is not running.
      void bridge
        .send({
          t: 'settings',
          allowPrivate: next.allowPrivate,
          askEveryConnect: next.askEveryConnect,
          allowedKeys: allowedKeyPairs(next.allowedKeys),
        })
        .catch(() => undefined);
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
            // New buttons for each request: a click that began on the last one does not answer this one.
            key={approval.sessionId}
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

  if (windowKind === 'cu-approve' || windowKind === 'cu-needs-you') {
    if (!computerUse || !cuWindows) return null;
    const Question = windowKind === 'cu-approve' ? CuApprove : CuNeedsYou;
    return <Question hub={computerUse} windows={cuWindows} />;
  }

  const liveDevices = computerUse && cuSettings && cuDevices ? (
    <LiveDevices
      hub={computerUse}
      settingsApi={cuSettings}
      devicesApi={cuDevices}
      onShowQuestion={({ device, question }) => void cuWindows?.open(windowOfQuestion(question), device)}
      drafts={cuDrafts}
      open={deviceToShow}
      onOpened={deviceShown}
      onOpenLink={(url) => void openExternal?.(url)}
    />
  ) : null;

  /** Also for good, when it was the first one. Signed out, it has not been shown yet. */
  const leaveGuide = (tab: HubTab) => {
    setShowGuide(false);
    setActiveTab(tab);
    if (settings.firstRunDone || !session) return;
    const next = { ...settings, firstRunDone: true };
    setSettings(next);
    settingsStore.save(next);
  };

  const consentNotice = computerUse ? (
    <ConsentNotice
      bridge={computerUse.device(HERE)}
      onNotify={sendNotification}
      onOpen={() => {
        setDeviceToShow(HERE);
        leaveGuide('devices');
      }}
    />
  ) : null;

  const updateBanner = updates ? (
    <UpdateBanner
      status={updateStatus}
      agentConnected={sidecarState.agent !== null}
      onInstall={updates.install}
      onOpen={(url) => void openExternal?.(url)}
    />
  ) : null;

  const notices = (
    <>
      {updateBanner}
      {consentNotice}
    </>
  );

  if (!authLoaded) {
    return (
      <main className="auth-shell">
        <p className="muted">Loading Unstuck…</p>
        {authSlow && !isMac() ? (
          <p className="muted">
            If your computer asks for access to the keychain, choose <strong>Always Allow</strong>. Unstuck keeps your sign-in there.
          </p>
        ) : null}
      </main>
    );
  }

  if (!session) {
    const openTab = SIGNED_OUT_TABS.includes(activeTab) ? activeTab : 'overview';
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
              const stored = await auth.pairSelfHosted({ relayUrl, code, name: computerName });
              const nextSettings = { ...settings, computerName };
              setSettings(nextSettings);
              settingsStore.save(nextSettings);
              signedIn(stored);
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
              await startCloudSignIn();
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
              // Cloud binds the short code to this sign-in's PKCE challenge: without a
              // pending sign-in there is nothing to match, so start one in the browser.
              if (!pendingPkce) {
                await startCloudSignIn();
                setAuthError('Finish signing in in your browser, then enter the code it shows.');
                return;
              }
              const stored = await exchangeCloudAuth({
                pending: pendingPkce,
                shortCode,
                computerName: settings.computerName,
                native: auth,
              });
              signedIn(stored);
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
          activeTab={openTab}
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
              <span>{openTab === 'overview' ? 'Connect Unstuck Desktop' : TAB_TITLES[openTab]}</span>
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
              {notices}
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
              ) : activeTab === 'devices' ? (
                <Devices
                  key="signed-out"
                  cloudApi={null}
                  onCopy={copyText}
                  controlDevices={controlDevices}
                  onControlRemoved={forgetDevice}
                  live={liveDevices}
                />
              ) : activeTab === 'settings' ? (
                <Settings
                  mode="self-hosted"
                  relayUrl="Not connected"
                  settings={settings}
                  update={updateStatus}
                  onCheckForUpdates={updates?.check}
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

  if (!settings.firstRunDone || showGuide) {
    return (
      <SetupGuide
        computerName={settings.computerName}
        mode={session.mode}
        agent={sidecarState.agent}
        error={sidecarState.lastError}
        notice={
          <>
            {notices}
            <EngineError error={sidecarState.lastError} />
          </>
        }
        controlDevices={controlDevices}
        onOpenAgentBrowser={async () => {
          if (sidecarState.lastError?.error === 'chrome_missing') bridge.dismissError();
          await bridge.openAgentBrowser();
        }}
        onCopy={copyText}
        onOpenKeys={() => leaveGuide('keys')}
        onDone={() => leaveGuide('overview')}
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
                Stop {sidecarState.agent.keyed === true ? sidecarState.agent.keyName : 'agent'}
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
            {notices}
            <EngineError error={sidecarState.lastError} />
            {sidecarState.pendingApproval ? (
              <div className="connect-banner" role="status">
                <span>
                  <strong><AgentName agent={sidecarState.pendingApproval} /></strong> wants to use{' '}
                  {sidecarState.pendingApproval.profileName}. <KeyBadge keyed={sidecarState.pendingApproval.keyed} />
                </span>
                <button type="button" className="btn btn-primary btn-sm" onClick={() => void windows?.openApprove()}>
                  Review
                </button>
              </div>
            ) : null}

            {sidecarState.needsYou ? (
              <div className="needs-you-banner" role="status">
                <span>
                  Your agent needs you: {needsYouAsk(sidecarState.needsYou.kind)} on {sidecarState.needsYou.site}
                </span>
                <button type="button" className="btn btn-sm" onClick={() => void windows?.openNeedsYou()}>
                  Show
                </button>
              </div>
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
                onOpenGuide={() => setShowGuide(true)}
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
            onCancel={async (url) => {
              const safe = validateViewerUrl(url);
              if (!safe) throw new Error('Untrusted viewer URL origin');
              await cancelRequest(safe);
            }}
          />
        ) : null}

        {activeTab === 'devices' ? (
          <Devices
            cloudApi={cloudApi}
            onCopy={copyText}
            currentDesktopId={session.desktopId}
            controlDevices={controlDevices}
            onControlRemoved={forgetDevice}
            live={liveDevices}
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
            update={updateStatus}
            onCheckForUpdates={updates?.check}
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
              await auth.signOut(true);
              setSession(null);
              setAuthView('signin');
              setAuthError(null);
            }}
          />
        ) : null}
          </div>
        </main>
      </div>
    </div>
  );
}
