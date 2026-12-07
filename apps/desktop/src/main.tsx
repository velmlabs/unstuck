import { StrictMode, useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { createSidecarBridge, createTauriTransport, type DesktopAppState } from './bridge';

const bridge = createSidecarBridge(createTauriTransport({ invoke, listen }));

function App() {
  const [state, setState] = useState<DesktopAppState>(() => bridge.getState());

  useEffect(() => {
    const unsubscribe = bridge.subscribe(setState);
    void bridge.start();
    return () => {
      unsubscribe();
      bridge.stop();
    };
  }, []);

  return (
    <main style={{ fontFamily: 'system-ui, sans-serif', padding: 24 }}>
      <h1>Unstuck</h1>
      <p>Status: {state.status}</p>
      {state.agent ? (
        <p>
          Agent: {state.agent.keyName} ({state.agent.profileName})
        </p>
      ) : null}
    </main>
  );
}

const rootEl = document.getElementById('root');
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
