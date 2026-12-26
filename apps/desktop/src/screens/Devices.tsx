import { useCallback, useEffect, useState, type ReactNode } from 'react';
import type { CloudApi, CloudDeviceInfo, CloudPairingCode } from '../cloud-api';
import { ControlDevices } from '../components/ControlDevices';
import type { ControlDevicesApi } from '../control-devices';
import { errorMessage } from '../state';

interface AccountDevicesProps {
  cloudApi: CloudApi;
  onCopy: (text: string) => Promise<void> | void;
  currentDesktopId?: string;
}

export interface DevicesProps extends Omit<AccountDevicesProps, 'cloudApi'> {
  /** Null without Unstuck Cloud: then only the devices that this computer keeps are shown. */
  cloudApi: CloudApi | null;
  controlDevices?: ControlDevicesApi;
  onControlRemoved?: (id: string) => void;
  /** The devices that the agent on this computer can work on. */
  live?: ReactNode;
}

/** Names for the systems a desktop reports (Node's platform names). */
const SYSTEMS: Record<string, string> = { darwin: 'macOS', win32: 'Windows', linux: 'Linux' };

function deviceTypeLabel(device: CloudDeviceInfo): string {
  switch (device.kind) {
    case 'desktop':
      return device.platform ? `Desktop · ${SYSTEMS[device.platform] ?? device.platform}` : 'Desktop';
    case 'android':
      return 'Android app';
    case 'browser':
      return 'Browser';
    default:
      return 'Phone';
  }
}

function deviceStatusSummary(device: CloudDeviceInfo): { label: string; badgeClass: string; detail?: string } {
  if (device.kind === 'desktop') {
    return {
      label: device.online ? 'Online' : 'Offline',
      badgeClass: device.online ? 'badge-ready' : 'badge-offline',
      detail: device.connectedAgent ? `Agent: ${device.connectedAgent}` : undefined,
    };
  }
  if (device.kind === 'android') {
    return {
      label: device.appRegistered ? 'App notifications ready' : 'Waiting for app',
      badgeClass: device.appRegistered ? 'badge-ready' : 'badge-offline',
    };
  }
  const channels: string[] = [];
  if (device.push && device.pushSubscribed) channels.push('Push');
  if (device.telegram && device.telegramLinked) channels.push('Telegram');
  if (channels.length > 0) {
    return { label: channels.join(', '), badgeClass: 'badge-ready' };
  }
  return { label: 'No channels enabled', badgeClass: 'badge-offline' };
}

export function Devices({ cloudApi, onCopy, currentDesktopId, controlDevices, onControlRemoved = () => {}, live }: DevicesProps) {
  return (
    <div className="stack">
      <h1 className="visually-hidden">Devices</h1>
      {live}
      {cloudApi ? <AccountDevices cloudApi={cloudApi} onCopy={onCopy} currentDesktopId={currentDesktopId} /> : null}
      {controlDevices ? <ControlDevices devices={controlDevices} onCopy={onCopy} onRemoved={onControlRemoved} /> : null}
    </div>
  );
}

/** The devices of the account: desktops, and phones that get alerts. */
function AccountDevices({ cloudApi, onCopy, currentDesktopId }: AccountDevicesProps) {
  const [devices, setDevices] = useState<CloudDeviceInfo[]>([]);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingLabel, setEditingLabel] = useState('');
  const [confirmRemove, setConfirmRemove] = useState<CloudDeviceInfo | null>(null);
  const [pairingCode, setPairingCode] = useState<CloudPairingCode | null>(null);
  const [pairingBusy, setPairingBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setDevices(await cloudApi.listDevices());
    } catch (err) {
      setError(errorMessage(err, 'Failed to load devices'));
    }
  }, [cloudApi]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function handleRename(id: string) {
    const trimmed = editingLabel.trim();
    if (!trimmed) return;
    setError(null);
    setNotice(null);
    try {
      await cloudApi.renameDevice(id, trimmed);
      setEditingId(null);
      setEditingLabel('');
      await refresh();
    } catch (err) {
      setError(errorMessage(err, 'Failed to rename device'));
    }
  }

  async function handleTest(device: CloudDeviceInfo) {
    setError(null);
    setNotice(null);
    try {
      const results = await cloudApi.testDevice(device.id);
      if (results.length === 0) {
        setNotice(`No active alert channels for ${device.label}.`);
      } else {
        const summary = results.map((r) => `${r.channel} (${r.status})`).join(', ');
        setNotice(`Test alert sent to ${device.label}: ${summary}`);
      }
    } catch (err) {
      setError(errorMessage(err, 'Failed to send test alert'));
    }
  }

  async function handleConfirmRemove() {
    if (!confirmRemove) return;
    const target = confirmRemove;
    setError(null);
    setNotice(null);
    try {
      await cloudApi.deleteDevice(target.id);
      setConfirmRemove(null);
      await refresh();
    } catch (err) {
      setError(errorMessage(err, 'Failed to remove device'));
    }
  }

  async function handlePairPhone() {
    setError(null);
    setNotice(null);
    setPairingBusy(true);
    try {
      setPairingCode(await cloudApi.createPairingCode());
    } catch (err) {
      setError(errorMessage(err, 'Failed to create pairing code'));
    } finally {
      setPairingBusy(false);
    }
  }

  async function handleClosePairing() {
    setPairingCode(null);
    await refresh();
  }

  return (
    <div className="stack">
      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}

      {notice ? (
        <div className="card" role="status">
          {notice}
        </div>
      ) : null}

      <section className="card" aria-labelledby="account-devices-title">
        <div className="card-header">
          <div>
            <h2 id="account-devices-title" className="card-title">
              Devices in your account
            </h2>
            <p className="card-subtitle">Phones that get alerts, and computers that are signed in.</p>
          </div>
          <button type="button" className="btn" disabled={pairingBusy} onClick={() => void handlePairPhone()}>
            {pairingBusy ? 'Creating code…' : 'Pair a phone'}
          </button>
        </div>
        {devices.length === 0 ? (
          <p className="muted" style={{ margin: 0 }}>
            No devices paired yet. Pair a phone to receive alerts on the go.
          </p>
        ) : (
          <table className="table">
            <thead>
              <tr>
                <th>Device</th>
                <th>Type</th>
                <th>Status</th>
                <th>Actions</th>
              </tr>
            </thead>
            <tbody>
              {devices.map((device) => {
                const status = deviceStatusSummary(device);
                const isDesktop = device.kind === 'desktop';
                return (
                  <tr key={device.id}>
                    <td>
                      {editingId === device.id ? (
                        <div className="row">
                          <input
                            className="input"
                            aria-label="Edit device name"
                            value={editingLabel}
                            onChange={(e) => setEditingLabel(e.target.value)}
                          />
                          <button type="button" className="btn btn-primary" onClick={() => void handleRename(device.id)}>
                            Save
                          </button>
                          <button
                            type="button"
                            className="btn"
                            onClick={() => {
                              setEditingId(null);
                              setEditingLabel('');
                            }}
                          >
                            Cancel
                          </button>
                        </div>
                      ) : (
                        <>
                          {device.label}
                          {currentDesktopId && device.id === currentDesktopId ? (
                            <span className="muted"> (this computer)</span>
                          ) : null}
                        </>
                      )}
                    </td>
                    <td>{deviceTypeLabel(device)}</td>
                    <td>
                      <div className="row">
                        <span className={`badge ${status.badgeClass}`}>{status.label}</span>
                        {status.detail ? <span className="muted">{status.detail}</span> : null}
                      </div>
                    </td>
                    <td>
                      <div className="row">
                        <button
                          type="button"
                          className="btn"
                          onClick={() => {
                            setEditingId(device.id);
                            setEditingLabel(device.label);
                          }}
                        >
                          Rename
                        </button>
                        {!isDesktop ? (
                          <button type="button" className="btn" onClick={() => void handleTest(device)}>
                            Test alert
                          </button>
                        ) : null}
                        <button type="button" className="btn btn-danger" onClick={() => setConfirmRemove(device)}>
                          Remove
                        </button>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </section>

      {confirmRemove ? (
        <div className="modal-backdrop">
          <div className="card stack" role="dialog" aria-label="Confirm device removal" style={{ maxWidth: 420, width: '100%' }}>
            <h2 style={{ margin: 0 }}>Remove {confirmRemove.label}?</h2>
            <p className="muted" style={{ margin: 0 }}>
              {confirmRemove.kind === 'desktop'
                ? 'This desktop will be disconnected and signed out.'
                : 'This device will stop receiving Unstuck alerts until paired again.'}
            </p>
            <div className="row" style={{ justifyContent: 'flex-end' }}>
              <button type="button" className="btn" onClick={() => setConfirmRemove(null)}>
                Cancel
              </button>
              <button type="button" className="btn btn-danger" onClick={() => void handleConfirmRemove()}>
                Confirm remove
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {pairingCode ? (
        <div className="modal-backdrop">
          <div className="card stack" role="dialog" aria-label="Pair a phone" style={{ maxWidth: 480, width: '100%' }}>
            <h2 style={{ margin: 0 }}>Pair a phone</h2>
            <p className="muted" style={{ margin: 0 }}>
              Open the link on your phone or enter this one-time code in the Unstuck app:
            </p>
            <div className="between">
              <pre className="code-block" style={{ margin: 0, fontSize: 18, flex: 1 }}>
                {pairingCode.display}
              </pre>
              <button type="button" className="btn" onClick={() => void onCopy(pairingCode.display)}>
                Copy code
              </button>
            </div>
            <div className="between">
              <pre className="code-block" style={{ margin: 0, flex: 1 }}>
                {pairingCode.url}
              </pre>
              <button type="button" className="btn" onClick={() => void onCopy(pairingCode.url)}>
                Copy link
              </button>
            </div>
            <div className="between">
              <span className="muted">
                Expires at {new Date(pairingCode.expiresAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
              </span>
              <button type="button" className="btn btn-primary" onClick={() => void handleClosePairing()}>
                Done
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
