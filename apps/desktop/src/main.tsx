import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { appDataDir, join } from '@tauri-apps/api/path';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { disable as disableAutostart, enable as enableAutostart } from '@tauri-apps/plugin-autostart';
import { onOpenUrl } from '@tauri-apps/plugin-deep-link';
import { sendNotification } from '@tauri-apps/plugin-notification';
import { openUrl } from '@tauri-apps/plugin-opener';
import { createTauriAuth } from './auth';
import { createTauriCloudTransport } from './cloud-api';
import { createCuHub, createCuTransport } from './computer-use';
import { createControlDevicesApi } from './control-devices';
import { createCuDevicesApi } from './cu-devices';
import { createCuSettingsApi } from './cu-settings';
import { createTauriInboxFetch } from './inbox';
import { createSidecarBridge, createTauriTransport, type NeedsYouPrompt, type PendingApproval } from './bridge';
import { createTauriUpdates } from './updates';
import { App, type WindowKind } from './App';
import { createWindowSeen, listenAs, WindowSeenContext } from './window';
import './styles.css';

const params = new URLSearchParams(window.location.search);
const rawKind = params.get('window');
const AUXILIARY_KINDS: readonly WindowKind[] = ['approve', 'needs-you', 'cu-approve', 'cu-needs-you'];
const windowKind: WindowKind = AUXILIARY_KINDS.find((kind) => kind === rawKind) ?? 'main';

// The live picture and whether the window is seen are for one window only.
const windowIpc = { invoke, listen: listenAs(getCurrentWindow().label, listen) };
const windowSeen = createWindowSeen(windowIpc);

const bridge = createSidecarBridge(createTauriTransport({ invoke, listen }));
const auth = createTauriAuth(invoke);
const cloudTransport = createTauriCloudTransport(invoke);
const fetchInbox = createTauriInboxFetch(invoke);
const updates = createTauriUpdates({ invoke, listen });
// Listens from the start, so that nothing computer use says is missed. A window that may not read the snapshot
// goes on without it.
const computerUse = createCuHub(createCuTransport(windowIpc), { controlsPicture: windowKind === 'main' });
const computerUseListening = computerUse.start().catch(() => undefined);

// The same folders as `engine_dir` and `runs_dir` in cu_settings.rs.
const cuSettings = createCuSettingsApi(invoke, async (phone) => join(await appDataDir(), 'computer-use', ...(phone ? [phone] : []), 'runs'));
const cuDevices = createCuDevicesApi(invoke);

const controlDevices = createControlDevicesApi({ invoke, listen });

const rootEl = document.getElementById('root');
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <WindowSeenContext.Provider value={windowSeen}>
        <App
          bridge={bridge}
          auth={auth}
          cloudTransport={cloudTransport}
          fetchInbox={fetchInbox}
          updates={updates}
          windowKind={windowKind}
          openExternal={(url) => openUrl(url)}
          sendNotification={async (title, body) => {
            sendNotification({ title, body });
          }}
          setAutostart={async (enabled) => {
            if (enabled) await enableAutostart();
            else await disableAutostart();
          }}
          onStatusChange={(status) => {
            void invoke('tray_set_status', { status }).catch(() => undefined);
          }}
          windows={{
            openApprove: async () => {
              await invoke('window_open_approve').catch(() => undefined);
            },
            openNeedsYou: async () => {
              await invoke('window_open_needs_you').catch(() => undefined);
            },
            closeAuxiliary: async (label) => {
              await invoke('window_close_auxiliary', { label }).catch(() => undefined);
            },
            openViewer: async (url) => {
              await invoke('window_open_viewer', { url });
            },
            getInitialPrompt: async (label) =>
              invoke<PendingApproval | NeedsYouPrompt | null>('window_get_prompt', { label }).catch(() => null),
          }}
          computerUse={computerUse}
          cuSettings={cuSettings}
          cuDevices={cuDevices}
          controlDevices={controlDevices}
          cuWindows={{
            open: async (label, device) => {
              await invoke(label === 'cu-approve' ? 'window_open_cu_approve' : 'window_open_cu_needs_you', { device }).catch(() => undefined);
            },
            close: async (label) => {
              await invoke('window_close_auxiliary', { label }).catch(() => undefined);
            },
            // Read after listening began: a question that closes later is then heard of, not left on the screen.
            getPrompt: async (label) => {
              await computerUseListening;
              return invoke('window_get_prompt', { label });
            },
          }}
          getComputerName={() => invoke<string | null>('system_computer_name').catch(() => null)}
          subscribeDeepLink={(handler) =>
            onOpenUrl((urls) => {
              for (const u of urls) handler(u);
            })
          }
        />
      </WindowSeenContext.Provider>
    </StrictMode>,
  );
}
