import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { CuBridge, CuHub, CuOpenQuestion, CuState } from '../computer-use';
import { deviceLabel, deviceToOpen, type CuDevice, type CuDeviceLabel, type CuDevicesApi, type CuSupport } from '../cu-devices';
import type { CuSettingsApi } from '../cu-settings';
import { AddPhone, NoPhones } from './AddPhone';
import { DeviceView, UnavailableDevice } from './DeviceView';
import { mayMoveFocus } from '../window';

export interface LiveDevicesProps {
  hub: CuHub;
  settingsApi: CuSettingsApi;
  devicesApi: CuDevicesApi;
  /** Shows the window of that question again. */
  onShowQuestion: (open: CuOpenQuestion) => void;
  onOpenLink: (url: string) => void;
  /** A device to show, whatever is open. */
  open?: string | null;
  onOpened?: () => void;
  /** The goals that are being typed, by device. Only in memory. */
  drafts: Map<string, string>;
}

/** The device that the person chose last. Kept while Unstuck is open. */
const LAST_DEVICE = 'cu-device';

/** This computer and the phones that the agent can work on: a card for each, and the one that is chosen. */
export function LiveDevices({ hub, settingsApi, devicesApi, onShowQuestion, onOpenLink, open = null, onOpened, drafts }: LiveDevicesProps) {
  const [devices, setDevices] = useState<CuDevice[] | null>(null);
  const [support, setSupport] = useState<CuSupport>({ computer: false, phones: false });
  const [error, setError] = useState<string | null>(null);
  const [chosen, setChosen] = useState<string>();
  const [adding, setAdding] = useState(false);
  /** Its page starts anew each time that it is asked for. */
  const [opens, setOpens] = useState(0);
  /** Counts the phones that were removed while their page was open. */
  const [removed, setRemoved] = useState(0);
  /** What is open now, for work that ends later. */
  const shown = useRef<string>(undefined);
  const pane = useRef<HTMLDivElement>(null);

  const refresh = useCallback(async () => {
    try {
      const [next, parts] = await Promise.all([devicesApi.list(), devicesApi.support()]);
      setSupport(parts);
      setDevices(next);
      setError(null);
      const labelOf = (d: CuDevice) => labelIn(parts, d, hub.device(d.id).getState());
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
    setAdding(false);
  }

  useEffect(() => {
    if (open === null) return;
    choose(open);
    setOpens((n) => n + 1);
    onOpened?.();
  }, [open, onOpened]);

  function focusPane() {
    if (mayMoveFocus(pane.current)) pane.current?.focus();
  }

  function handleRemoved(id: string) {
    drafts.delete(id);
    setDevices((before) => before && before.filter((d) => d.id !== id));
    if (shown.current === id) setRemoved((n) => n + 1);
    void refresh();
  }

  // Only once the next page is there: around the settings of a phone the pane is no box that can have the focus.
  useEffect(() => {
    if (removed) focusPane();
  }, [removed]);

  // The chosen one may have been removed.
  const device = devices?.find((d) => d.id === chosen) ?? devices?.[0];
  useEffect(() => {
    shown.current = adding ? undefined : device?.id;
  }, [adding, device?.id]);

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
                <DeviceCard device={d} bridge={hub.device(d.id)} support={support} chosen={!adding && d === device} onChoose={() => choose(d.id)} />
              </li>
            ))}
            <li>
              <button type="button" className="device-add" aria-current={adding || undefined} onClick={() => setAdding(true)}>
                + Add a phone
              </button>
            </li>
          </ul>
          <div className="device-pane" ref={pane} tabIndex={-1}>
            {adding && !support.phones ? (
              <NoPhones onClose={() => setAdding(false)} />
            ) : adding ? (
              <AddPhone
                devices={devices}
                api={devicesApi}
                onOpenLink={onOpenLink}
                onClose={() => setAdding(false)}
                onChanged={refresh}
                onAdded={(id) => {
                  choose(id);
                  focusPane();
                }}
              />
            ) : !isSupported(support, device) ? (
              <UnavailableDevice
                key={device.id}
                device={device}
                settingsApi={settingsApi}
                devicesApi={devicesApi}
                onRemoved={() => handleRemoved(device.id)}
              />
            ) : (
              <DeviceView
                key={`${device.id} ${opens}`}
                device={device}
                otherNames={devices.filter((d) => d !== device).map((d) => d.name)}
                bridge={hub.device(device.id)}
                settingsApi={settingsApi}
                devicesApi={devicesApi}
                onShowQuestion={(question) => onShowQuestion({ device: device.id, question })}
                onChanged={refresh}
                onRemoved={() => handleRemoved(device.id)}
                drafts={drafts}
              />
            )}
          </div>
        </div>
      ) : null}
    </>
  );
}

const isSupported = (support: CuSupport, { kind }: CuDevice) => (kind === 'phone' ? support.phones : support.computer);

const labelIn = (support: CuSupport, device: CuDevice, state: CuState): CuDeviceLabel =>
  isSupported(support, device) ? deviceLabel(device.enabled, state) : 'Not available';

const SYSTEMS = { android: 'Phone', linux: 'Linux', macos: 'macOS', windows: 'Windows' };
const BADGES: Record<CuDeviceLabel, string> = {
  Ready: 'ready',
  'Getting ready': 'agent',
  Working: 'agent',
  'Needs you': 'needs_you',
  Paused: 'offline',
  'Taken over': 'agent',
  Off: 'offline',
  'Not connected': 'offline',
  'Not available': 'offline',
};

export function DeviceBadge({ label }: { label: CuDeviceLabel }) {
  return <span className={`badge badge-${BADGES[label]}`}>{label}</span>;
}

interface DeviceCardProps {
  device: CuDevice;
  bridge: CuBridge;
  support: CuSupport;
  chosen: boolean;
  onChoose: () => void;
}

function DeviceCard({ device, bridge, support, chosen, onChoose }: DeviceCardProps) {
  const state = useSyncExternalStore(bridge.subscribe, bridge.getState);
  const here = state.status ? SYSTEMS[state.status.device] : 'Computer';
  const apps = device.apps.length;
  return (
    <button type="button" className="device-card" aria-current={chosen || undefined} onClick={onChoose}>
      <span className="device-card-head">
        <strong title={device.name}>{device.name}</strong>
        <DeviceBadge label={labelIn(support, device, state)} />
      </span>
      <small>
        {device.kind === 'phone' ? 'Phone' : here}
        {isSupported(support, device) ? ` · ${apps || 'no'} ${apps === 1 ? 'app' : 'apps'} allowed` : null}
      </small>
    </button>
  );
}
