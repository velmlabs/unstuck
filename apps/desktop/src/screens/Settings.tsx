import { useState, type FormEvent } from 'react';
import type { AuthMode } from '../auth';
import { AgentName } from '../components/AgentName';
import { deviceIdOf, type LocalSettings } from '../state';
import type { UpdateStatus } from '../updates';

export interface SettingsProps {
  mode: AuthMode;
  relayUrl: string;
  settings: LocalSettings;
  update?: UpdateStatus | null;
  onCheckForUpdates?: () => Promise<void>;
  onUpdateSettings: (next: LocalSettings) => void;
  onRenameComputer: (name: string) => Promise<void>;
  onToggleAutostart: (enabled: boolean) => Promise<void>;
  onSignOut: () => Promise<void>;
}

function updateText(update: UpdateStatus): string {
  switch (update.state) {
    case 'off':
      return 'This copy was built without automatic updates.';
    case 'idle':
      return 'Updates are downloaded automatically.';
    case 'checking':
      return 'Checking for updates…';
    case 'latest':
      return 'You have the latest version.';
    case 'downloading':
      return `Downloading ${update.version}…`;
    case 'ready':
      return `${update.version} installs when you restart or quit.`;
    case 'installing':
      return `Installing ${update.version}…`;
    case 'check_failed':
      return `Couldn't check: ${update.detail}`;
    case 'install_failed':
      return `Couldn't install: ${update.detail}`;
  }
}

export function Settings({
  mode,
  relayUrl,
  settings,
  update,
  onCheckForUpdates,
  onUpdateSettings,
  onRenameComputer,
  onToggleAutostart,
  onSignOut,
}: SettingsProps) {
  const [nameInput, setNameInput] = useState(settings.computerName);
  const [savingName, setSavingName] = useState(false);

  async function handleSaveName(e: FormEvent) {
    e.preventDefault();
    const trimmed = nameInput.trim();
    if (!trimmed) return;
    setSavingName(true);
    try {
      await onRenameComputer(trimmed);
    } finally {
      setSavingName(false);
    }
  }

  function removeAllowedKey(keyId: string, profileId: string) {
    onUpdateSettings({
      ...settings,
      allowedKeys: settings.allowedKeys.filter((k) => k.keyId !== keyId || k.profileId !== profileId),
    });
  }

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>Settings</h1>

      <section className="card stack">
        <form className="row" onSubmit={(e) => void handleSaveName(e)}>
          <label className="stack" style={{ flex: 1, gap: 4 }}>
            <span>Computer name</span>
            <input
              className="input"
              aria-label="Computer name"
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
            />
          </label>
          <button type="submit" className="btn btn-primary" disabled={savingName || !nameInput.trim()}>
            Save name
          </button>
        </form>

        <label className="row">
          <input
            type="checkbox"
            checked={settings.startAtLogin}
            onChange={(e) => void onToggleAutostart(e.target.checked)}
          />
          <span>Start at login</span>
        </label>

        <label className="row">
          <input
            type="checkbox"
            checked={settings.askEveryConnect}
            onChange={(e) => onUpdateSettings({ ...settings, askEveryConnect: e.target.checked })}
          />
          <span>Ask before every connect</span>
        </label>

        <label className="row">
          <input
            type="checkbox"
            checked={settings.allowPrivate}
            onChange={(e) => onUpdateSettings({ ...settings, allowPrivate: e.target.checked })}
          />
          <span>Allow my local network</span>
        </label>
      </section>

      <section className="card stack">
        <h2 style={{ margin: 0, fontSize: 15 }}>Always-allowed keys</h2>
        {settings.allowedKeys.length === 0 ? (
          <p className="muted" style={{ margin: 0 }}>
            No keys are always allowed.
          </p>
        ) : (
          <ul style={{ margin: 0, paddingLeft: 18 }}>
            {settings.allowedKeys.map((entry) => (
              <li key={`${entry.keyId}:${entry.profileId}`} className="between" style={{ padding: '4px 0' }}>
                <span>
                  <AgentName agent={{ keyName: entry.keyName, keyed: deviceIdOf(entry) !== null }} /> (
                  {deviceIdOf(entry) ? 'device key' : <code>…{entry.keyHint}</code>}) on {entry.profileName}
                </span>
                <button
                  type="button"
                  className="btn"
                  aria-label={`Remove ${deviceIdOf(entry) ? entry.keyName : `an agent that calls itself “${entry.keyName}”`} on ${entry.profileName}`}
                  onClick={() => removeAllowedKey(entry.keyId, entry.profileId)}
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="card stack">
        <div className="between">
          <div>
            <strong>Relay in use</strong>
            <div className="muted" style={{ fontSize: 12 }}>
              {relayUrl} ({mode === 'cloud' ? 'Unstuck Cloud' : 'Self-hosted'})
            </div>
          </div>
          <button type="button" className="btn btn-danger" onClick={() => void onSignOut()}>
            Sign out
          </button>
        </div>
      </section>

      {update ? (
        <section className="card between">
          <div>
            <strong>Unstuck {update.current}</strong>
            <div className="muted" style={{ fontSize: 12 }} role="status">
              {updateText(update)}
            </div>
          </div>
          {update.state === 'off' ? null : (
            <button
              type="button"
              className="btn"
              disabled={update.state === 'checking' || update.state === 'downloading' || update.state === 'installing'}
              onClick={() => void onCheckForUpdates?.()}
            >
              Check for updates
            </button>
          )}
        </section>
      ) : null}
    </div>
  );
}
