import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { CuBridge, CuHub, CuOpenQuestion } from '../computer-use';
import { deviceLabel, deviceToOpen, type CuDevice, type CuDeviceLabel, type CuDevicesApi } from '../cu-devices';
import type { CuSettingsApi } from '../cu-settings';
import { AddPhone } from './AddPhone';
import { DeviceView } from './DeviceView';

export interface LiveDevicesProps {
  hub: CuHub;
  settingsApi: CuSettingsApi;
  devicesApi: CuDevicesApi;
  /** Shows the window of that question again. */
  onShowQuestion: (open: CuOpenQuestion) => void;
  onOpenLink: (url: string) => void;
}

/** The device that the person chose last. Kept while Unstuck is open. */
const LAST_DEVICE = 'cu-device';
const ADDING = 'add';

/** This computer and the phones that the agent can work on: a card for each, and the one that is chosen. */
export function LiveDevices({ hub, settingsApi, devicesApi, onShowQuestion, onOpenLink }: LiveDevicesProps) {
  const [devices, setDevices] = useState<CuDevice[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** The id of a device, or `ADDING`. */
  const [chosen, setChosen] = useState<string>();
  const pane = useRef<HTMLDivElement>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await devicesApi.list();
      setDevices(next);
      setError(null);
      const labelOf = (d: CuDevice) => deviceLabel(d.enabled, hub.device(d.id).getState());
      // Only once: what happens on another device later does not take the page away from the person.
      setChosen((before) => before ?? deviceToOpen(next, labelOf, sessionStorage.getItem(LAST_DEVICE)));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [devicesApi, hub]);

  useEffect(() => void refresh(), [refresh]);

  function choose(id: string) {
    sessionStorage.setItem(LAST_DEVICE, id);
    setChosen(id);
  }

  const adding = chosen === ADDING;
  // The chosen one may have been removed.
  const device = devices?.find((d) => d.id === chosen) ?? devices?.[0];

  return (
    <>
      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}
      {devices && device ? (
        <div className="devices-layout">
          <ul className="device-list" aria-label="Devices">
            {devices.map((d) => (
              <li key={d.id}>
                <DeviceCard device={d} bridge={hub.device(d.id)} chosen={!adding && d === device} onChoose={() => choose(d.id)} />
              </li>
            ))}
            <li>
              <button type="button" className="device-add" aria-current={adding || undefined} onClick={() => setChosen(ADDING)}>
                + Add a phone
              </button>
            </li>
          </ul>
          <div className="device-pane" ref={pane} tabIndex={-1}>
            {adding ? (
              <AddPhone
                devices={devices}
                api={devicesApi}
                onOpenLink={onOpenLink}
                onClose={() => setChosen(device.id)}
                onAdded={async (id) => {
                  await refresh();
                  choose(id);
                  pane.current?.focus();
                }}
              />
            ) : (
              <DeviceView
                key={device.id}
                device={device}
                otherNames={devices.filter((d) => d !== device).map((d) => d.name)}
                bridge={hub.device(device.id)}
                settingsApi={settingsApi}
                devicesApi={devicesApi}
                onShowQuestion={(question) => onShowQuestion({ device: device.id, question })}
                onChanged={refresh}
                onRemoved={() => pane.current?.focus()}
              />
            )}
          </div>
        </div>
      ) : null}
    </>
  );
}

const SYSTEMS = { android: 'Phone', linux: 'Linux', macos: 'macOS', windows: 'Windows' };
const BADGES: Record<CuDeviceLabel, string> = {
  Ready: 'ready',
  Working: 'agent',
  'Needs you': 'needs_you',
  Paused: 'offline',
  Off: 'offline',
  'Not connected': 'offline',
};

export function DeviceBadge({ label }: { label: CuDeviceLabel }) {
  return <span className={`badge badge-${BADGES[label]}`}>{label}</span>;
}

interface DeviceCardProps {
  device: CuDevice;
  bridge: CuBridge;
  chosen: boolean;
  onChoose: () => void;
}

function DeviceCard({ device, bridge, chosen, onChoose }: DeviceCardProps) {
  const state = useSyncExternalStore(bridge.subscribe, bridge.getState);
  const here = state.status ? SYSTEMS[state.status.device] : 'Computer';
  const apps = device.apps.length;
  return (
    <button type="button" className="device-card" aria-current={chosen || undefined} onClick={onChoose}>
      <span className="device-card-head">
        <strong title={device.name}>{device.name}</strong>
        <DeviceBadge label={deviceLabel(device.enabled, state)} />
      </span>
      <small>
        {device.kind === 'phone' ? 'Phone' : here} · {apps || 'no'} {apps === 1 ? 'app' : 'apps'} allowed
      </small>
    </button>
  );
}
